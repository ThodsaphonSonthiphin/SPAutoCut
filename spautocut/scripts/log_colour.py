#!/usr/bin/env python3
"""Normal colour for DJI footage filmed in D-Log M (ADR spautocut-0012).

  log_colour.py luts PATH... [--luts DIR] [--out luts.json]
      Find the flat DJI videos (MP4, MOV) under PATH that were filmed in D-Log M, and the
      .cube their camera needs. Writes a JSON object of file -> .cube for
      `filmcraft-cli direct --input-luts luts.json`. A log file whose camera has no .cube in
      the LUT folder is left as shot and named on stderr.

  log_colour.py stitch TRIP|OSV... [--out-dir DIR] [--luts DIR] [--rosmo360 PATH] [--force]
      Stitch each Osmo 360 .OSV into a 5760x2880 equirect MP4 with rOsmo360, horizon levelled
      (ADR spautocut-0005). A clip filmed in D-Log M gets the Osmo 360 .cube while it is
      stitched, at 10 bits, before the MP4 is cut down to 8. rOsmo360's MP4 has no date, so the
      clip's recording time (rosmo360 info, UTC) is written into it with exiftool: AutoCut then
      sorts it by when it was filmed (decision log 2026-12-07, clock-sync). A clip already
      stitched is skipped unless --force. Given one trip folder, the MP4s go in its
      `dji 360 stitched` folder (decision log 2026-12-07, ingest-path); else --out-dir is needed.

A folder whose name starts with _ or . (the trip's _vlog, a drive's hidden folders) is never read.

How a clip is known to be log: DJI tags D-Log M video BT.709 like any other. DJI's own metadata
says it: the first `djmd` sample's stream colour mode (protobuf field 2 -> 4 -> 1), which
exiftool -ee shows as `Dvtm_<model>_2-4-1`. 19 is D-Log M, and a missing value is normal colour.
For an .OSV, `rosmo360 info` gives the colour.

The LUT folder (default ~/SPAutoCut-luts) holds DJI's .cube files, named as DJI ships them
("DJI OSMO Action 5 Pro D-Log M to Rec.709 V1.cube"). They are DJI's files: never in this repo.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

D_LOG_M = 19
LUTS = Path("~/SPAutoCut-luts")
VIDEO = {".mp4", ".mov"}
OSV = {".osv"}
EQUIRECT_SIZE = "5760x2880"
OSMO_360 = "Osmo 360"
# exiftool reads every metadata sample of a clip: a few seconds each, so a few at once
WORKERS = 4
# the trip folder (decision log 2026-12-07, ingest-path): the stitched 360 clips, read as footage
STITCHED = "dji 360 stitched"


def camera_key(name: str) -> str:
    """A camera model or a .cube's name as a key: lower case, letters and digits only, without
    "dji" in front and without what follows "D-Log" ("DJI OSMO Action 5 Pro D-Log M to …" and
    "DJI OsmoAction5 Pro" are both "osmoaction5pro")."""
    head = re.split(r"(?i)d-?log", name, maxsplit=1)[0]
    key = re.sub(r"[^a-z0-9]", "", head.lower())
    return key[3:] if key.startswith("dji") else key


def cubes(folder: Path) -> dict[str, Path]:
    """The D-Log M .cube files in `folder`, by camera key (the first by name wins)."""
    out: dict[str, Path] = {}
    if not folder.is_dir():
        return out
    for f in sorted(folder.iterdir()):
        if f.suffix.lower() == ".cube" and re.search(r"(?i)d-?log ?m", f.name):
            out.setdefault(camera_key(f.name), f)
    return out


def colour_mode(tags: dict) -> int | None:
    """DJI's colour mode from one file's exiftool -ee -U tags: the number, 0 (normal) when a DJI
    file has none, None when the file is not DJI's."""
    mode = None
    dji = False
    for k, v in tags.items():
        if k.startswith("Dvtm_"):
            dji = True
            if k.endswith("_2-4-1"):
                m = re.match(r"\s*(\d+)", str(v))
                if m:
                    mode = int(m.group(1))
    if not dji and "DJI" not in str(tags.get("Encoder", "")) + str(tags.get("Model", "")):
        return None
    return mode if mode is not None else 0


def read_tags(file: Path) -> dict:
    """The tags `colour_mode` needs, from exiftool -ee -U."""
    r = subprocess.run(
        ["exiftool", "-j", "-ee", "-U", "-Model", "-Encoder", "-Dvtm*", str(file)],
        capture_output=True,
        text=True,
        check=False,
    )
    try:
        got = json.loads(r.stdout or "[]")
    except json.JSONDecodeError:
        return {}
    return got[0] if got and isinstance(got[0], dict) else {}


def made_here(f: Path, root: Path) -> bool:
    """True when `f` is in a folder under `root` whose name starts with _ or .: the videos the
    pipeline made (`<trip>/_vlog`) and a drive's hidden folders are never read as footage."""
    try:
        folders = f.relative_to(root).parts[:-1]
    except ValueError:
        return False
    return any(p.startswith(("_", ".")) for p in folders)


def trip_folder(paths: list[str]) -> Path | None:
    """The trip folder: the one path given, when it is a folder."""
    if len(paths) != 1:
        return None
    path = Path(paths[0]).expanduser()
    return path if path.is_dir() else None


def files_under(paths: list[str], exts: set[str]) -> list[Path]:
    out: list[Path] = []
    for p in paths:
        path = Path(p).expanduser()
        if path.is_dir():
            out.extend(
                sorted(
                    f
                    for f in path.rglob("*")
                    if f.is_file() and f.suffix.lower() in exts and not f.name.startswith("._") and not made_here(f, path)
                )
            )
        elif path.is_file() and path.suffix.lower() in exts:
            out.append(path)
    return out


def plan_luts(found: list[tuple[Path, dict]], luts: dict[str, Path]) -> tuple[dict[str, str], list[str]]:
    """From each file's tags: the log files' .cube (file -> .cube) and the log files left as
    shot (no .cube for their camera)."""
    given: dict[str, str] = {}
    left: list[str] = []
    for file, tags in found:
        if colour_mode(tags) != D_LOG_M:
            continue
        cube = luts.get(camera_key(str(tags.get("Model", ""))))
        if cube is None:
            left.append(f"{file}: D-Log M from {tags.get('Model', 'an unknown camera')}, no .cube for it: left as shot")
        else:
            given[str(file)] = str(cube)
    return given, left


def cmd_luts(a: argparse.Namespace) -> int:
    luts = cubes(Path(a.luts).expanduser())
    files = files_under(a.paths, VIDEO)
    with ThreadPoolExecutor(WORKERS) as pool:
        tags = list(pool.map(read_tags, files))
    given, left = plan_luts(list(zip(files, tags)), luts)
    for line in left:
        print(line, file=sys.stderr)
    text = json.dumps(given, indent=1, ensure_ascii=False)
    if a.out:
        Path(a.out).expanduser().write_text(text + "\n", encoding="utf-8")
        print(f"{len(given)} of {len(files)} video(s) filmed in D-Log M get a LUT: {a.out}", file=sys.stderr)
    else:
        print(text)
    return 0


def edit_file(osv: Path, seconds: float, cube: Path | None) -> dict:
    """rOsmo360's edit for one whole clip, as the full sphere (equirect, 2:1, straight ahead,
    horizon levelled by default), with `cube` applied before anything else."""
    cut: dict = {"input": str(osv), "in": 0, "out": seconds, "keyframes": [{"t": 0, "yaw": 0, "pitch": 0, "projection": "equirect"}]}
    if cube is not None:
        cut["lut"] = str(cube)
    return {"aspect": "2:1", "cuts": [cut]}


def quicktime_utc(recorded: str) -> str | None:
    """rosmo360 info's `recorded` ("2026-11-29T03:18:36.000000Z") as exiftool's QuickTime date in
    UTC ("2026:11:29 03:18:36+00:00"); None when it is not a UTC time."""
    m = re.fullmatch(r"(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.\d+)?(?:Z|\+00:00)", recorded.strip())
    if not m:
        return None
    y, mo, d, h, mi, se = m.groups()
    return f"{y}:{mo}:{d} {h}:{mi}:{se}+00:00"


def write_date(mp4: Path, when: str) -> bool:
    """Write `when` (exiftool's QuickTime form, UTC) as the MP4's creation time: the movie header
    AutoCut reads, and the tracks' and media's dates."""
    tags = [f"-{t}={when}" for t in ("QuickTime:CreateDate", "QuickTime:ModifyDate", "Track*Date", "Media*Date")]
    r = subprocess.run(["exiftool", "-q", "-overwrite_original", "-api", "QuickTimeUTC", *tags, str(mp4)], capture_output=True, text=True, check=False)
    return r.returncode == 0


def rosmo360_path(given: str | None) -> str:
    if given:
        return given
    found = shutil.which("rosmo360")
    if found:
        return found
    return str(Path("~/.local/rosmo360/bin/rosmo360").expanduser())


def cmd_stitch(a: argparse.Namespace) -> int:
    tool = rosmo360_path(a.rosmo360)
    luts = cubes(Path(a.luts).expanduser())
    cube = luts.get(camera_key(OSMO_360))
    trip = trip_folder(a.paths)
    if a.out_dir is None and trip is None:
        print("--out-dir is needed unless one trip folder is given", file=sys.stderr)
        return 2
    out_dir = Path(a.out_dir).expanduser() if a.out_dir else trip / STITCHED
    out_dir.mkdir(parents=True, exist_ok=True)
    failed = 0
    for osv in files_under(a.paths, OSV):
        out = out_dir / f"{osv.stem}.mp4"
        if out.exists() and not a.force:
            print(json.dumps({"osv": str(osv), "out": str(out), "skipped": "already stitched"}))
            continue
        r = subprocess.run([tool, "info", str(osv)], capture_output=True, text=True, check=False)
        try:
            info = json.loads(r.stdout)
            seconds = float(info["duration"])
        except (json.JSONDecodeError, KeyError, TypeError, ValueError):
            print(f"{osv}: rosmo360 info failed: {(r.stderr or r.stdout).strip()[:300]}", file=sys.stderr)
            failed += 1
            continue
        log = info.get("colour") == "D-Log M"
        if log and cube is None:
            print(f"{osv}: D-Log M, but no Osmo 360 .cube in {a.luts}: stitched as shot", file=sys.stderr)
        use = cube if log else None
        edit = out_dir / f".{osv.stem}.edit.json"
        edit.write_text(json.dumps(edit_file(osv.resolve(), seconds, use)), encoding="utf-8")
        part = out_dir / f".{osv.stem}.part.mp4"
        r = subprocess.run([tool, "export", str(edit), "--size", EQUIRECT_SIZE, "-o", str(part)], check=False)
        if r.returncode != 0 or not part.exists():
            print(f"{osv}: rosmo360 export failed ({r.returncode})", file=sys.stderr)
            failed += 1
            continue
        when = quicktime_utc(str(info.get("recorded", "")))
        dated = when is not None and write_date(part, when)
        if not dated:
            print(f"{osv}: its recording time ({info.get('recorded')}) was not written: AutoCut will see it undated", file=sys.stderr)
        os.replace(part, out)
        edit.unlink(missing_ok=True)
        print(json.dumps({"osv": str(osv), "out": str(out), "colour": info.get("colour"), "lut": str(use) if use else None, "seconds": seconds, "recorded": info.get("recorded"), "dated": dated}))
    return 1 if failed else 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    lu = sub.add_parser("luts", help="flat DJI videos filmed in D-Log M -> luts.json")
    lu.add_argument("paths", nargs="+")
    lu.add_argument("--luts", default=str(LUTS))
    lu.add_argument("--out")
    st = sub.add_parser("stitch", help=".OSV -> equirect MP4, D-Log M with the Osmo 360 LUT")
    st.add_argument("paths", nargs="+")
    st.add_argument("--out-dir", help=f"default: <trip>/{STITCHED}")
    st.add_argument("--luts", default=str(LUTS))
    st.add_argument("--rosmo360")
    st.add_argument("--force", action="store_true")
    a = ap.parse_args(argv)
    return cmd_luts(a) if a.cmd == "luts" else cmd_stitch(a)


if __name__ == "__main__":
    sys.exit(main())
