"""Tests for log_colour.py: python3 -m unittest discover -s spautocut/scripts"""

import tempfile
import unittest
from pathlib import Path

import log_colour as lc


class CameraKey(unittest.TestCase):
    def test_a_model_and_its_cube_meet(self):
        self.assertEqual(lc.camera_key("DJI OsmoAction5 Pro"), "osmoaction5pro")
        self.assertEqual(lc.camera_key("DJI OSMO Action 5 Pro D-Log M to Rec.709 V1.cube"), "osmoaction5pro")
        self.assertEqual(lc.camera_key("DJI Osmo 360 D-Log M to Rec.709 V1.cube"), lc.camera_key(lc.OSMO_360))
        self.assertNotEqual(lc.camera_key("DJI OSMO Action 4 D-Log M to Rec.709 V1.cube"), "osmoaction5pro")


class ColourMode(unittest.TestCase):
    def test_dji_metadata_says_log(self):
        self.assertEqual(lc.colour_mode({"Model": "DJI OsmoAction5 Pro", "Dvtm_ac204_2-4-1": "19 (0x13, signed -10)"}), 19)
        self.assertEqual(lc.colour_mode({"Dvtm_ac204_2-4-1": 19}), 19)

    def test_a_dji_file_without_the_field_is_normal(self):
        self.assertEqual(lc.colour_mode({"Encoder": "DJI OsmoAction5 Pro", "Dvtm_ac204_1-1-1": "dvtm_ac204.proto"}), 0)
        self.assertEqual(lc.colour_mode({"Model": "DJI OsmoAction5 Pro"}), 0)

    def test_another_cameras_file_is_not_dji(self):
        self.assertIsNone(lc.colour_mode({"Model": "SM-S928B"}))
        self.assertIsNone(lc.colour_mode({}))


class PlanLuts(unittest.TestCase):
    def test_log_files_get_their_cameras_cube_the_rest_nothing(self):
        with tempfile.TemporaryDirectory() as d:
            for name in ["DJI OSMO Action 5 Pro D-Log M to Rec.709 V1.cube", "DJI Osmo 360 D-Log M to Rec.709 V1.cube", "notes.txt", "creative look.cube"]:
                Path(d, name).write_text("LUT_3D_SIZE 2\n")
            luts = lc.cubes(Path(d))
            self.assertEqual(sorted(luts), ["osmo360", "osmoaction5pro"])
            found = [
                (Path("a/DJI_0030_D.MP4"), {"Model": "DJI OsmoAction5 Pro", "Dvtm_ac204_2-4-1": "19 (0x13, signed -10)"}),
                (Path("a/DJI_0031_D.MP4"), {"Model": "DJI OsmoAction5 Pro", "Dvtm_ac204_1-1-1": "x"}),
                (Path("a/DJI_0040_D.MP4"), {"Model": "DJI Osmo Pocket 3", "Dvtm_hg101_2-4-1": "19"}),
                (Path("a/20261108_1.mp4"), {"Model": "SM-S928B"}),
            ]
            given, left = lc.plan_luts(found, luts)
            self.assertEqual(given, {"a/DJI_0030_D.MP4": str(Path(d, "DJI OSMO Action 5 Pro D-Log M to Rec.709 V1.cube"))})
            self.assertEqual(len(left), 1)
            self.assertIn("DJI_0040_D.MP4", left[0])
            self.assertIn("left as shot", left[0])

    def test_no_lut_folder_is_no_luts(self):
        self.assertEqual(lc.cubes(Path("/nonexistent/luts")), {})


class EditFile(unittest.TestCase):
    def test_the_whole_clip_as_the_full_sphere_with_its_lut(self):
        e = lc.edit_file(Path("/m/CAM_0033_D.OSV"), 111.44, Path("/l/osmo360.cube"))
        self.assertEqual(e["aspect"], "2:1")
        (cut,) = e["cuts"]
        self.assertEqual((cut["input"], cut["in"], cut["out"], cut["lut"]), ("/m/CAM_0033_D.OSV", 0, 111.44, "/l/osmo360.cube"))
        self.assertEqual(cut["keyframes"], [{"t": 0, "yaw": 0, "pitch": 0, "projection": "equirect"}])
        self.assertNotIn("lut", lc.edit_file(Path("/m/x.OSV"), 5, None)["cuts"][0])


class TripFolder(unittest.TestCase):
    def test_stitch_reads_the_trip_but_not_its_made_folders(self):
        with tempfile.TemporaryDirectory() as d:
            trip = Path(d, "trip")
            for rel in ["dji 360/a.OSV", "_vlog/b.OSV", ".Trashes/c.OSV", "d.OSV"]:
                Path(trip, rel).parent.mkdir(parents=True, exist_ok=True)
                Path(trip, rel).write_text("")
            self.assertEqual(sorted(f.name for f in lc.files_under([str(trip)], lc.OSV)), ["a.OSV", "d.OSV"])
            self.assertEqual(lc.trip_folder([str(trip)]), trip)
            self.assertIsNone(lc.trip_folder([str(trip / "dji 360"), str(trip / "d.OSV")]))
            self.assertIsNone(lc.trip_folder([str(trip / "d.OSV")]))
            # two places and no --out-dir: stitch refuses before it runs anything
            self.assertEqual(lc.main(["stitch", str(trip / "dji 360"), str(trip / "d.OSV"), "--rosmo360", "/nonexistent"]), 2)


class QuicktimeUtc(unittest.TestCase):
    def test_rosmo360s_recorded_time_as_exiftools_utc(self):
        self.assertEqual(lc.quicktime_utc("2026-11-29T03:18:36.000000Z"), "2026:11:29 03:18:36+00:00")
        self.assertEqual(lc.quicktime_utc("2026-11-29T03:18:36Z"), "2026:11:29 03:18:36+00:00")
        self.assertEqual(lc.quicktime_utc(" 2026-11-29T03:18:36+00:00 "), "2026:11:29 03:18:36+00:00")

    def test_a_time_that_is_not_utc_is_not_written(self):
        for bad in ["", "2026-11-29 03:18:36", "2026-11-29T10:18:36+07:00", "yesterday"]:
            self.assertIsNone(lc.quicktime_utc(bad), bad)


if __name__ == "__main__":
    unittest.main()
