"""Tests for day_split.py: python3 -m unittest discover -s spautocut/scripts"""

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


class Brief(unittest.TestCase):
    def test_filming_order_unless_a_free_order(self):
        self.assertEqual(ds.brief_of("a 30 s reel of the day", False), f"a 30 s reel of the day {ds.ORDER}")
        self.assertEqual(ds.brief_of("a 30 s reel of the day", True), "a 30 s reel of the day")
        self.assertEqual(ds.brief_of("", False), ds.ORDER)
        self.assertEqual(ds.aspect_slug("9:16"), "9x16")


if __name__ == "__main__":
    unittest.main()
