#!/usr/bin/env python3
"""One video per day of a trip (decision log 2026-12-07, day-split).

  day_split.py days PATH... [--out days.json]
      Group the photos and videos under PATH by the Thai calendar day (UTC+7, cut at midnight)
      they were filmed on, each day's files in filming order. A file's time is AutoCut's
      `media.captureDate` (what `direct` itself reads), else the date and time in its file name
      (DJI_20261108145457_…, VID_20261108_105650_…, Samsung's 20261108_105650…), read as Thai
      time. A file with neither goes in no day: it is listed under "undated". An .OSV is listed
      under "not stitched" (stitch it first: log_colour.py stitch).

  day_split.py direct PATH... --out-dir DIR [--day 2026-11-28] [--aspects 9:16,16:9]
                     [--brief "…"] [--free-order] [-- <more filmcraft-cli direct options>]
      Run `filmcraft-cli direct` once per day (and per aspect) on that day's files, exporting
      DIR/<day>-9x16.mp4 and so on; each run's JSON answer goes beside it as
      DIR/<day>-9x16.json, and DIR/days.json holds the grouping. The brief asks for the places in
      filming order with one hook shot first, unless --free-order (the owner's "let Claude work").
      With --director host, plan each day from its dry run, then build that day alone with
      --day DAY -- --director host --plan plan.json --bpm N.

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

THAI = timezone(timedelta(hours=7))
MEDIA = {".mp4", ".mov", ".m4v", ".insv", ".jpg", ".jpeg", ".heic", ".heif", ".png"}
UNSTITCHED = {".osv"}
# proxies and sidecars that sit beside the footage
SKIP = {".lrf", ".lrv", ".json", ".srt", ".xmp", ".aae", ".thm"}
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
            if f.name.startswith(".") or ext in SKIP:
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
    r = subprocess.run([cli, "run", "-"], input=script + "\n", capture_output=True, text=True, check=False)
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
    return {"days": days, "undated": undated, "notStitched": [str(f) for f in raw], "trip": len(days) >= 2}


def brief_of(brief: str, free: bool) -> str:
    """The brief each day's run gets: the owner's, and the filming order unless a free order."""
    brief = brief.strip()
    return brief if free else f"{brief} {ORDER}".strip()


def aspect_slug(aspect: str) -> str:
    return aspect.replace(":", "x")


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
    cli = cli_path(a.cli)
    out = Path(a.out_dir).expanduser()
    out.mkdir(parents=True, exist_ok=True)
    got = split(a.paths, cli)
    (out / "days.json").write_text(json.dumps(got, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    say(got)
    days = {d: f for d, f in got["days"].items() if a.day in (None, d)}
    if a.day and not days:
        print(f"no files on {a.day}: the days are {', '.join(got['days']) or 'none'}", file=sys.stderr)
        return 2
    failed = 0
    for day, files in days.items():
        for aspect in [x.strip() for x in a.aspects.split(",") if x.strip()]:
            name = f"{day}-{aspect_slug(aspect)}"
            args = [cli, "direct", *[e["file"] for e in files], "--aspect", aspect, "--brief", brief_of(a.brief, a.free_order), *rest]
            if "--dry-run" not in rest:
                args += ["--export", str(out / f"{name}.mp4")]
            print(f"{name}: {len(files)} file(s)", file=sys.stderr)
            with open(out / f"{name}.json", "w", encoding="utf-8") as answer:
                r = subprocess.run(args, stdout=answer, check=False)
            if r.returncode != 0:
                print(f"{name}: direct failed ({r.returncode})", file=sys.stderr)
                failed += 1
    return 1 if failed else 0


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
    dr.add_argument("--out-dir", required=True)
    dr.add_argument("--day")
    dr.add_argument("--aspects", default="9:16")
    dr.add_argument("--brief", default="")
    dr.add_argument("--free-order", action="store_true")
    dr.add_argument("--cli")
    a = ap.parse_args(argv)
    return cmd_days(a) if a.cmd == "days" else cmd_direct(a, rest)


if __name__ == "__main__":
    sys.exit(main())
