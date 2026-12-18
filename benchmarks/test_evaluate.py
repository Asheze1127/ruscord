import csv
from contextlib import redirect_stdout
import io
from pathlib import Path
import tempfile
import unittest
import zipfile

from evaluate import frames, game, main, timings, video


def frame_rows(modify=lambda app, trial: 10):
    return [
        {"app": app, "trial": str(trial), "frame_ms": str(modify(app, trial))}
        for app in ("off", "discord", "pico")
        for trial in range(1, 6)
        for _ in range(100)
    ]


class Evaluation(unittest.TestCase):
    def test_low_uses_slowest_percent(self):
        summary = frames([10] * 198 + [35, 45])
        self.assertAlmostEqual(summary["mean_fps"], 1000 * 200 / 2060)
        self.assertEqual(summary["one_percent_low"], 25)
        with self.assertRaises(ValueError):
            frames([1] * 99)

    def test_game_comparison_and_noise(self):
        state, _ = game(frame_rows())
        self.assertEqual(state, "PASS")
        state, report = game(frame_rows(lambda a, t: 10.2 if a == "pico" else 10))
        self.assertEqual(state, "FAIL")
        self.assertIn("discord", report)
        state, _ = game(frame_rows(lambda a, t: 11 if t == 3 else 10))
        self.assertEqual(state, "BLOCKED")
        rows = frame_rows()
        rows[0] = dict(rows[0], frame_ms="NaN")
        with self.assertRaises(ValueError):
            game(rows)
        with self.assertRaises(ValueError):
            game(rows[100:])

    def test_timings(self):
        with self.assertRaises(ValueError):
            timings("P07", [{"ms": "10"}] * 9)
        for gate, limit, count in (("P06", 150, 300), ("P07", 1000, 10), ("P08", 67, 300)):
            state, _ = timings(gate, [{"ms": str(limit)}] * count)
            self.assertEqual(state, "PASS")
            state, _ = timings(gate, [{"ms": str(limit + 0.01)}] * count)
            self.assertEqual(state, "FAIL")
            with self.assertRaises(ValueError):
                timings(gate, [{"ms": "-1"}] * count)

    def test_video_release_and_absent_traffic(self):
        def observation(**updates):
            return dict(
                dict(
                    unwatched_bytes="0",
                    unwatched_decode_frames="0",
                    released_ms="60000",
                    active_resources="0",
                ),
                **updates,
            )

        self.assertEqual(video([observation()])[0], "PASS")
        for change in (
            {"released_ms": "60001"},
            {"unwatched_bytes": "1"},
            {"active_resources": "1"},
            {"unwatched_decode_frames": "1"},
        ):
            self.assertEqual(video([observation(), observation(**change)])[0], "FAIL")
        for bad in ([], [observation(unwatched_bytes="-1")]):
            with self.assertRaises(ValueError):
                video(bad)

    def test_cli_zip_and_latency(self):
        with tempfile.TemporaryDirectory() as td, redirect_stdout(io.StringIO()):
            target = Path(td) / "app.zip"
            target.write_bytes(b"not a package")
            with self.assertRaises(ValueError):
                main(["P10", str(target)])
            with zipfile.ZipFile(target, "w") as archive:
                archive.writestr("fake.exe", "fixture")
            self.assertEqual(main(["P10", str(target)]), 0)
            csvfile = Path(td) / "fixture.csv"
            with csvfile.open("w", newline="") as file:
                writer = csv.writer(file)
                writer.writerow(["ms"])
                writer.writerows([[1001]] * 10)
            self.assertEqual(main(["P07", str(csvfile)]), 1)
