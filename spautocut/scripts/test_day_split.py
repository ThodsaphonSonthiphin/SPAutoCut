"""Tests for day_split.py: python3 -m unittest discover -s spautocut/scripts"""

import json
import tempfile
import unittest
from datetime import datetime
from pathlib import Path

import day_split as ds


def thai(*t: int) -> int:
    return int(datetime(*t, tzinfo=ds.THAI).timestamp())


class NameTime(unittest.TestCase):
    def test_the_cameras_names_carry_thai_time(self):
        self.assertEqual(ds.name_time("DJI_20261108145457_0030_D.MP4"), thai(2026, 11, 8, 14, 54, 57))
        self.assertEqual(ds.name_time("VID_20261108_105650_775.mp4"), thai(2026, 11, 8, 10, 56, 50))
        self.assertEqual(ds.name_time("20261108_235959.mp4"), thai(2026, 11, 8, 23, 59, 59))
        self.assertEqual(ds.name_time("CAM_20261129101835_0044_D.mp4"), thai(2026, 11, 29, 10, 18, 35))

    def test_a_name_without_a_real_date_has_none(self):
        for name in ["raw.mp4", "clip_2026.mp4", "20261332_101010.mp4", "120261108145457.mp4", "IMG_1234.HEIC"]:
            self.assertIsNone(ds.name_time(name), name)


class Days(unittest.TestCase):
    def test_a_day_is_the_thai_calendar_cut_at_midnight(self):
        self.assertEqual(ds.day_of(thai(2026, 11, 28, 23, 59, 59)), "2026-11-28")
        self.assertEqual(ds.day_of(thai(2026, 11, 29, 0, 0, 0)), "2026-11-29")
        # 17:30 UTC is 00:30 the next day in Thailand
        self.assertEqual(ds.day_of(int(datetime(2026, 11, 28, 17, 30, tzinfo=ds.timezone.utc).timestamp())), "2026-11-29")

    def test_files_go_to_their_day_in_filming_order_the_undated_to_none(self):
        late = Path("a/CAM_20261128235000_0001_D.mp4")
        after = Path("a/CAM_20261129003000_0002_D.mp4")
        morning = Path("b/VID_x.mp4")
        lost = Path("b/raw.mp4")
        early = Path("a/CAM_20261128170000_0003_D.mp4")
        # the file's own time wins over its name's; a name dates a file without one
        times = {morning: thai(2026, 11, 29, 9, 0, 0), early: thai(2026, 11, 28, 17, 0, 5)}
        days, undated = ds.group([late, after, morning, lost, early], times)
        self.assertEqual(list(days), ["2026-11-28", "2026-11-29"])
        self.assertEqual([e["file"] for e in days["2026-11-28"]], [str(early), str(late)])
        self.assertEqual([e["from"] for e in days["2026-11-28"]], ["file", "name"])
        self.assertEqual([e["file"] for e in days["2026-11-29"]], [str(after), str(morning)])
        self.assertEqual(undated, [str(lost)])


class Files(unittest.TestCase):
    def test_media_osv_and_what_is_skipped(self):
        with tempfile.TemporaryDirectory() as d:
            for name in ["a.MP4", "b.LRF", "c.OSV", "d.jpg", ".e.mp4", "f.json", "g.txt"]:
                Path(d, name).write_text("")
            media, raw = ds.files_under([d])
            self.assertEqual([f.name for f in media], ["a.MP4", "d.jpg"])
            self.assertEqual([f.name for f in raw], ["c.OSV"])


class TripFolder(unittest.TestCase):
    def tree(self, d: str) -> Path:
        trip = Path(d, "เชียงใหม่ 2569")
        for rel in [
            "dji 360/CAM_20261128194857_0037_D.OSV",
            "dji 360/CAM_20261128194857_0037_D.LRF",
            "dji 360/CAM_20261129101835_0044_D.OSV",
            "dji 360 stitched/CAM_20261128194857_0037_D.mp4",
            "dji 360 stitched/.CAM_20261129101835_0044_D.part.mp4",
            "s24 ultra/20261128_101010.jpg",
            "s24 ultra/raw.mp4",
            "_vlog/2026-11-28-9x16.mp4",
            "_vlog/old/2026-11-28-16x9.mp4",
            ".Trashes/501/x.mp4",
        ]:
            Path(trip, rel).parent.mkdir(parents=True, exist_ok=True)
            Path(trip, rel).write_text("12345")
        return trip

    def test_made_videos_and_hidden_folders_are_never_footage(self):
        with tempfile.TemporaryDirectory() as d:
            trip = self.tree(d)
            media, raw = ds.files_under([str(trip)])
            self.assertEqual(
                [f.relative_to(trip).as_posix() for f in media],
                ["dji 360 stitched/CAM_20261128194857_0037_D.mp4", "s24 ultra/20261128_101010.jpg", "s24 ultra/raw.mp4"],
            )
            # an .OSV with its stitched MP4 is not "not stitched"
            self.assertEqual([Path(f).name for f in ds.not_stitched(media, raw)], ["CAM_20261129101835_0044_D.OSV"])

    def test_one_folder_is_the_trip_and_its_name_the_trips(self):
        with tempfile.TemporaryDirectory() as d:
            trip = self.tree(d)
            got = ds.split([str(trip)], "/nonexistent/filmcraft-cli")
            self.assertEqual(got["name"], "เชียงใหม่ 2569")
            self.assertEqual(ds.split([str(trip / "dji 360"), str(trip / "s24 ultra")], "/nonexistent/filmcraft-cli")["name"], None)
            # several folders and no --out-dir: no place for the videos
            self.assertEqual(ds.main(["direct", str(trip / "dji 360"), str(trip / "s24 ultra")]), 2)


class Qa(unittest.TestCase):
    def test_a_video_with_an_error_is_not_ready(self):
        with tempfile.TemporaryDirectory() as d:
            vlog = Path(d, "trip", "_vlog")
            vlog.mkdir(parents=True)
            warn = {"check": "mix", "severity": "warning", "seconds": 0.0, "message": "too much bass"}
            Path(vlog, "2026-11-28-9x16.qa.json").write_text(json.dumps({"errors": 0, "warnings": 1, "findings": [warn]}))
            self.assertEqual(ds.main(["qa", str(vlog.parent)]), 0)
            got = ds.qa_summary(vlog)
            self.assertEqual((got["errors"], got["warnings"], got["ready"]), (0, 1, True))
            self.assertEqual(got["videos"][0]["messages"], ["warning: mix at 0.0 s: too much bass"])
            black = {"check": "black", "severity": "error", "seconds": 4.5, "message": "12 black frames"}
            Path(vlog, "2026-11-29-9x16.qa.json").write_text(json.dumps({"errors": 1, "warnings": 0, "findings": [black]}))
            Path(vlog, "2026-11-30-9x16.qa.json").write_text("{not json")
            got = ds.qa_summary(vlog)
            self.assertEqual([v["errors"] for v in got["videos"]], [0, 1, 1])
            self.assertFalse(got["ready"])
            self.assertEqual(ds.main(["qa", str(vlog)]), 1)
            # no video at all is not ready either
            self.assertEqual(ds.main(["qa", d]), 1)


class Brief(unittest.TestCase):
    def test_filming_order_unless_a_free_order(self):
        self.assertEqual(ds.brief_of("a 30 s reel of the day", False), f"a 30 s reel of the day {ds.ORDER}")
        self.assertEqual(ds.brief_of("a 30 s reel of the day", True), "a 30 s reel of the day")
        self.assertEqual(ds.brief_of("", False), ds.ORDER)
        self.assertEqual(ds.aspect_slug("9:16"), "9x16")


class Shapes(unittest.TestCase):
    def test_the_highlight_is_planned_in_9_16_and_the_rest_reframed(self):
        self.assertEqual(ds.shapes("9:16,16:9"), ("9:16", ["16:9"]))
        self.assertEqual(ds.shapes("16:9, 9:16"), ("9:16", ["16:9"]))
        self.assertEqual(ds.shapes("9:16"), ("9:16", []))
        self.assertEqual(ds.shapes("16:9"), ("16:9", []))
        self.assertEqual(ds.shapes("16:9,1:1,16:9"), ("16:9", ["1:1"]))
        self.assertEqual(ds.shapes(""), ("9:16", []))

    def test_the_reframe_turns_the_saved_edit_and_exports_it_as_direct_does(self):
        lines = [json.loads(x) for x in ds.reframe_script("16:9", Path("/o/d-16x9.mp4"), "center").splitlines()]
        self.assertEqual([x["id"] for x in lines], ["sequence.autoReframe", "file.exportMedia"])
        self.assertEqual(lines[0]["params"], {"aspect": "16:9", "fallback": "center", "wait": True})
        self.assertEqual(
            lines[1]["params"],
            {"path": "/o/d-16x9.mp4", "burnCaptions": True, "vr": False, "wait": True, "preset": "YouTube 1080p Full HD"},
        )
        vertical = json.loads(ds.reframe_script("9:16", Path("v.mp4"), "blur").splitlines()[1])["params"]
        self.assertEqual(vertical["preset"], "Social Vertical 1080×1920")
        square = json.loads(ds.reframe_script("1:1", Path("s.mp4"), "blur").splitlines()[1])["params"]
        self.assertEqual((square.get("format"), "preset" in square), ("h264", False))

    def test_a_run_answer_fails_on_any_line_not_ok(self):
        good = '{"id":"sequence.autoReframe","ok":true,"result":{}}\n{"id":"file.exportMedia","ok":true,"result":{}}\n'
        self.assertEqual(ds.failed_lines(good), [])
        bad = '{"id":"sequence.autoReframe","ok":true}\nnoise\n{"id":"file.exportMedia","ok":false,"error":"disk full"}\n'
        self.assertEqual(ds.failed_lines(bad), ["file.exportMedia: disk full"])


if __name__ == "__main__":
    unittest.main()
