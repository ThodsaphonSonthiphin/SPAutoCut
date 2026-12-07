#!/usr/bin/env python3
"""One video per day of a trip (decision log 2026-12-07, day-split).

  day_split.py days PATH... [--out days.json]
      Group the photos and videos under PATH by the Thai calendar day (UTC+7, cut at midnight)
      they were filmed on, each day's files in filming order. A file's time is AutoCut's
      `media.captureDate` (what `direct` itself reads), else the date and time in its file name
      (DJI_20261108145457_…, VID_20261108_105650_…, Samsung's 20261108_105650…), read as Thai
      time. A file with neither goes in no day: it is listed under "undated". An .OSV without its
      stitched MP4 (same name) is listed under "not stitched" (stitch it first: log_colour.py stitch).

  day_split.py direct PATH... [--out-dir DIR] [--day 2026-11-28] [--aspects 9:16,16:9]
                     [--fallback center|blur|letterbox] [--brief "…"] [--free-order]
                     [-- <more filmcraft-cli direct options>]
      Run `filmcraft-cli direct` once per day on that day's files, in the main shape (9:16 for
      the highlight reel, when it is asked for; else the first of --aspects), exporting
      DIR/<day>-9x16.mp4 and saving the edit as DIR/<day>.fcproj. Every other shape is made
      from that same edit with `sequence.autoReframe` and exported beside it (DIR/<day>-16x9.mp4),
      so both files have the same shots and length (decision log 2026-12-07, two-orientations):
      a 360 shot's camera is turned to the new frame, a flat shot follows its subject, and where
      no subject is found the --fallback (default center) frames it. Each step's JSON answer is
      DIR/<day>-<shape>.json, and DIR/days.json holds the grouping. The brief asks for the places
      in filming order with one hook shot first, unless --free-order (the owner's "let Claude
      work"). With --director host, plan each day once from its dry run (in the main shape), then
      build that day alone with --day DAY -- --director host --plan plan.json --bpm N.

  day_split.py qa TRIP|DIR
      Read AutoCut's QA of every video in <trip>/_vlog (each <video>.qa.json): its errors and
      warnings, with their messages. Exit 1 when any video has an error: it is not ready to
      upload (decision log 2026-12-07, run-status).

The trip folder (decision log 2026-12-07, ingest-path): give PATH as one folder, named after the
trip, with a subfolder per device; its name is the trip's name (days.json "name"). The videos go
in <trip>/_vlog/ unless --out-dir. A folder whose name starts with _ or . is never read as footage.

The trip video made beside the daily ones when there are two days or more is ticket trip-vlog.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

from log_colour import made_here, trip_folder

THAI = timezone(timedelta(hours=7))
MEDIA = {".mp4", ".mov", ".m4v", ".insv", ".jpg", ".jpeg", ".heic", ".heif", ".png"}
UNSTITCHED = {".osv"}
# proxies and sidecars that sit beside the footage
SKIP = {".lrf", ".lrv", ".json", ".srt", ".xmp", ".aae", ".thm"}
# the main shape of the highlight reel (two-orientations); the other shapes are reframed from it
MAIN_SHAPE = "9:16"
# what `direct` exports each shape with (crates/autocut/src/director.rs, export)
PRESETS = {"9:16": "Social Vertical 1080×1920", "16:9": "YouTube 1080p Full HD"}
# where the finished videos of a trip go: <trip>/_vlog, never read as footage
VLOG = "_vlog"
# options of `direct` the script sets itself
OWN = {"--aspect", "--export", "--save", "--save-as", "--project"}
ORDER = (
    "Keep the places in the order they were filmed; only the first shot may be the day's best picture, as a hook."
)
# a date and time in a file name: 20261108145457, 20261108_145457, 20261108-145457
NAME_TIME = re.compile(r"(?<!\d)(20\d{2})(\d{2})(\d{2})[_-]?(\d{2})(\d{2})(\d{2})(?!\d)")


def name_time(name: str) -> int | None:
    """The Unix time of the date and time in a file name, read as Thai time; None without one."""
    m = NAME_TIME.search(name)
    if not m:
        return None
    try:
        t = datetime(*(int(g) for g in m.groups()), tzinfo=THAI)
    except ValueError:
        return None
    return int(t.timestamp())


def day_of(unix: int) -> str:
    """The Thai calendar day of a Unix time, cut at midnight: 2026-11-28."""
    return datetime.fromtimestamp(unix, THAI).strftime("%Y-%m-%d")


def files_under(paths: list[str]) -> tuple[list[Path], list[Path]]:
    """The media files under `paths`, and the .OSV files (not stitched yet)."""
    media: list[Path] = []
    raw: list[Path] = []
    for p in paths:
        path = Path(p).expanduser()
        found = sorted(f for f in path.rglob("*") if f.is_file()) if path.is_dir() else [path] if path.is_file() else []
        for f in found:
            ext = f.suffix.lower()
            if f.name.startswith(".") or ext in SKIP or made_here(f, path):
                continue
            if ext in UNSTITCHED:
                raw.append(f)
            elif ext in MEDIA:
                media.append(f)
    return media, raw


def cli_path(given: str | None) -> str:
    if given:
        return given
    built = Path(__file__).resolve().parents[2] / "target" / "release" / "filmcraft-cli"
    return shutil.which("filmcraft-cli") or str(built)


def capture_times(cli: str, files: list[Path]) -> dict[Path, int]:
    """AutoCut's `media.captureDate` of each file (Unix seconds), for the files it has one for."""
    if not files:
        return {}
    script = "\n".join(
        json.dumps(c) for c in [{"id": "file.import", "params": {"paths": [str(f) for f in files]}}, {"id": "media.captureDate", "params": {}}]
    )
    try:
        r = subprocess.run([cli, "run", "-"], input=script + "\n", capture_output=True, text=True, check=False)
    except OSError as e:
        print(f"{cli}: {e.strerror}: every file is dated by its name only", file=sys.stderr)
        return {}
    imported: list[int] = []
    dates: dict[int, int] = {}
    for line in r.stdout.splitlines():
        try:
            v = json.loads(line)
        except json.JSONDecodeError:
            continue
        if v.get("id") == "file.import":
            imported = [i for i in (v.get("result") or {}).get("items", []) if isinstance(i, int)]
        elif v.get("id") == "media.captureDate":
            for it in (v.get("result") or {}).get("items", []):
                if isinstance(it.get("item"), int) and isinstance(it.get("unix"), int):
                    dates[it["item"]] = it["unix"]
    if len(imported) != len(files):
        print(f"filmcraft-cli imported {len(imported)} of {len(files)} file(s): the rest are dated by their names only", file=sys.stderr)
    return {f: dates[i] for f, i in zip(files, imported) if i in dates}


def group(files: list[Path], times: dict[Path, int]) -> tuple[dict[str, list[dict]], list[str]]:
    """Each day's files in filming order (`{"file", "time", "from"}`), and the undated files."""
    days: dict[str, list[dict]] = {}
    undated: list[str] = []
    for f in files:
        t, src = times.get(f), "file"
        if t is None:
            t, src = name_time(f.name), "name"
        if t is None:
            undated.append(str(f))
            continue
        days.setdefault(day_of(t), []).append({"file": str(f), "time": datetime.fromtimestamp(t, THAI).isoformat(), "from": src, "unix": t})
    for d in days.values():
        d.sort(key=lambda e: (e["unix"], e["file"]))
    return dict(sorted(days.items())), undated


def split(paths: list[str], cli: str) -> dict:
    files, raw = files_under(paths)
    days, undated = group(files, capture_times(cli, files))
    trip = trip_folder(paths)
    return {
        "name": trip.resolve().name if trip else None,
        "days": days,
        "undated": undated,
        "notStitched": not_stitched(files, raw),
        "trip": len(days) >= 2,
    }


def not_stitched(media: list[Path], raw: list[Path]) -> list[str]:
    """The .OSV files with no stitched MP4 of the same name among the footage."""
    stitched = {f.stem.lower() for f in media if f.suffix.lower() == ".mp4"}
    return [str(f) for f in raw if f.stem.lower() not in stitched]


def brief_of(brief: str, free: bool) -> str:
    """The brief each day's run gets: the owner's, and the filming order unless a free order."""
    brief = brief.strip()
    return brief if free else f"{brief} {ORDER}".strip()


def aspect_slug(aspect: str) -> str:
    return aspect.replace(":", "x")


def shapes(aspects: str) -> tuple[str, list[str]]:
    """The shape the edit is planned in, and the shapes reframed from it: 9:16 first when it is
    asked for (the highlight reel's main shape), each shape once."""
    asked: list[str] = []
    for a in (x.strip() for x in aspects.split(",")):
        if a and a not in asked:
            asked.append(a)
    if not asked:
        return MAIN_SHAPE, []
    main = MAIN_SHAPE if MAIN_SHAPE in asked else asked[0]
    return main, [a for a in asked if a != main]


def reframe_script(aspect: str, out: Path, fallback: str) -> str:
    """The `filmcraft-cli run` lines that reframe the saved edit (its active sequence) to `aspect`
    and export the copy as `direct` exports: captions burned in, flat (not tagged 360)."""
    export: dict = {"path": str(out), "burnCaptions": True, "vr": False, "wait": True}
    if aspect in PRESETS:
        export["preset"] = PRESETS[aspect]
    else:
        export["format"] = "h264"
    lines = [
        {"id": "sequence.autoReframe", "params": {"aspect": aspect, "fallback": fallback, "wait": True}},
        {"id": "file.exportMedia", "params": export},
    ]
    return "".join(json.dumps(x, ensure_ascii=False) + "\n" for x in lines)


def failed_lines(output: str) -> list[str]:
    """The errors in a `filmcraft-cli run` answer: each line that is not `"ok": true`."""
    bad: list[str] = []
    for line in output.splitlines():
        try:
            v = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(v, dict) and v.get("ok") is not True:
            bad.append(f"{v.get('id')}: {v.get('error') or v}")
    return bad


def cmd_days(a: argparse.Namespace) -> int:
    got = split(a.paths, cli_path(a.cli))
    text = json.dumps(got, indent=1, ensure_ascii=False)
    if a.out:
        Path(a.out).expanduser().write_text(text + "\n", encoding="utf-8")
    else:
        print(text)
    say(got)
    return 0


def say(got: dict) -> None:
    for day, files in got["days"].items():
        print(f"{day}: {len(files)} file(s)", file=sys.stderr)
    for f in got["undated"]:
        print(f"undated, in no day: {f}", file=sys.stderr)
    for f in got["notStitched"]:
        print(f"not stitched (log_colour.py stitch first): {f}", file=sys.stderr)


def cmd_direct(a: argparse.Namespace, rest: list[str]) -> int:
    clash = sorted(OWN.intersection(rest))
    if clash:
        print(f"{', '.join(clash)}: set by day_split.py itself; leave them out", file=sys.stderr)
        return 2
    cli = cli_path(a.cli)
    trip = trip_folder(a.paths)
    if a.out_dir is None and trip is None:
        print("--out-dir is needed unless one trip folder is given", file=sys.stderr)
        return 2
    out = Path(a.out_dir).expanduser() if a.out_dir else trip / VLOG
    out.mkdir(parents=True, exist_ok=True)
    got = split(a.paths, cli)
    (out / "days.json").write_text(json.dumps(got, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    say(got)
    days = {d: f for d, f in got["days"].items() if a.day in (None, d)}
    if a.day and not days:
        print(f"no files on {a.day}: the days are {', '.join(got['days']) or 'none'}", file=sys.stderr)
        return 2
    main, others = shapes(a.aspects)
    dry = "--dry-run" in rest
    failed = 0
    for day, files in days.items():
        name = f"{day}-{aspect_slug(main)}"
        project = out / f"{day}.fcproj"
        args = [cli, "direct", *[e["file"] for e in files], "--aspect", main, "--brief", brief_of(a.brief, a.free_order), *rest]
        if not dry:
            args += ["--export", str(out / f"{name}.mp4"), "--save-as", str(project)]
        print(f"{name}: {len(files)} file(s)", file=sys.stderr)
        with open(out / f"{name}.json", "w", encoding="utf-8") as answer:
            r = subprocess.run(args, stdout=answer, check=False)
        if r.returncode != 0:
            print(f"{name}: direct failed ({r.returncode})", file=sys.stderr)
            failed += 1
            continue
        if dry:
            continue
        for aspect in others:
            other = f"{day}-{aspect_slug(aspect)}"
            print(f"{other}: reframed from {name}", file=sys.stderr)
            r = subprocess.run(
                [cli, "--project", str(project), "run", "-"],
                input=reframe_script(aspect, out / f"{other}.mp4", a.fallback),
                capture_output=True,
                text=True,
                check=False,
            )
            (out / f"{other}.json").write_text(r.stdout, encoding="utf-8")
            bad = failed_lines(r.stdout)
            if r.returncode != 0 or bad:
                print(f"{other}: reframe failed ({r.returncode}): {'; '.join(bad)[:300] or r.stderr.strip()[:300]}", file=sys.stderr)
                failed += 1
    return 1 if failed else 0


def qa_summary(folder: Path) -> dict:
    """The QA of each video in `folder` (`<video>.qa.json` beside `<video>.mp4`): errors, warnings
    and their messages. A QA file that cannot be read counts as an error."""
    videos: list[dict] = []
    for f in sorted(folder.glob("*.qa.json")):
        name = f.name[: -len(".qa.json")]
        try:
            qa = json.loads(f.read_text(encoding="utf-8"))
            findings = [x for x in qa.get("findings", []) if isinstance(x, dict)]
            errors, warnings = int(qa.get("errors", 0)), int(qa.get("warnings", 0))
        except (OSError, ValueError, TypeError, AttributeError) as e:
            videos.append({"video": name, "errors": 1, "warnings": 0, "messages": [f"error: the QA file cannot be read: {e}"]})
            continue
        messages = [f"{x.get('severity', '?')}: {x.get('check', '?')} at {x.get('seconds', 0):.1f} s: {x.get('message', '')}" for x in findings]
        videos.append({"video": name, "errors": errors, "warnings": warnings, "messages": messages})
    return {
        "videos": videos,
        "errors": sum(v["errors"] for v in videos),
        "warnings": sum(v["warnings"] for v in videos),
        "ready": bool(videos) and all(v["errors"] == 0 for v in videos),
    }


def cmd_qa(a: argparse.Namespace) -> int:
    path = Path(a.path).expanduser()
    folder = path / VLOG if (path / VLOG).is_dir() else path
    got = qa_summary(folder)
    print(json.dumps(got, indent=1, ensure_ascii=False))
    if not got["videos"]:
        print(f"{folder}: no QA file (<video>.qa.json): nothing was exported here", file=sys.stderr)
        return 1
    for v in got["videos"]:
        print(f"{v['video']}: {v['errors']} error(s), {v['warnings']} warning(s)", file=sys.stderr)
    return 0 if got["ready"] else 1


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    rest: list[str] = []
    if "--" in argv:
        k = argv.index("--")
        argv, rest = argv[:k], argv[k + 1 :]
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    dy = sub.add_parser("days", help="group files by Thai calendar day")
    dy.add_argument("paths", nargs="+")
    dy.add_argument("--out")
    dy.add_argument("--cli")
    dr = sub.add_parser("direct", help="direct one video per day")
    dr.add_argument("paths", nargs="+")
    dr.add_argument("--out-dir", help=f"default: <trip>/{VLOG}")
    dr.add_argument("--day")
    dr.add_argument("--aspects", default="9:16")
    dr.add_argument("--fallback", default="center", choices=["center", "blur", "letterbox"])
    dr.add_argument("--brief", default="")
    dr.add_argument("--free-order", action="store_true")
    dr.add_argument("--cli")
    qa = sub.add_parser("qa", help="AutoCut's QA of every video in <trip>/_vlog; exit 1 on an error")
    qa.add_argument("path", help="the trip folder, or the folder of the videos")
    a = ap.parse_args(argv)
    if a.cmd == "qa":
        return cmd_qa(a)
    return cmd_days(a) if a.cmd == "days" else cmd_direct(a, rest)


if __name__ == "__main__":
    sys.exit(main())
