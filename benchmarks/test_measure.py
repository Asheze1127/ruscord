import csv
import ctypes as c
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import Mock, patch
from contextlib import redirect_stdout

from measure import capture, compare, conditions, main, measure, summarize
from process_metrics import Entry, Memory, Process, Windows, descendants, reader


class Stub:
    def __init__(self, triples):
        self.source = iter(triples)
        self.read_calls = 0

    def tree(self, pid):
        self.read_calls += 1
        return next(self.source)


class Clock:
    def __init__(self):
        self.t = 0.0

    def now(self):
        return self.t

    def wait(self, seconds):
        self.t += seconds


def process(cpu, footprint=1, start=100):
    return Process(start, cpu, footprint * 2**20, footprint * 2**21)


class Sampler(unittest.TestCase):
    def test_windows_abi_and_private_working_set_with_mocked_calls(self):
        self.assertEqual(c.sizeof(Entry), 568)
        self.assertEqual(c.sizeof(Memory), 96)
        kernel = Mock()
        kernel.CreateToolhelp32Snapshot.return_value = 42
        kernel.OpenProcess.side_effect = lambda rights, inherit, pid: pid + 100
        entries = iter([(3, 2), (2, 1), (4, 1)])

        def enumerate_next(handle, target):
            pair = next(entries, None)
            if pair is None:
                return False
            target.pid, target.parent = pair
            return True

        def times(handle, created, exited, cpu_kernel, cpu_user):
            created.value = handle
            cpu_kernel.value = 1_000_000
            cpu_user.value = 4_000_000
            return True

        def memory(handle, target, size):
            target = c.cast(target, c.POINTER(Memory)).contents
            target.ws, target.private_ws, target.private_bytes = 111, 22, 333
            return True

        kernel.Process32FirstW.side_effect = enumerate_next
        kernel.Process32NextW.side_effect = enumerate_next
        kernel.GetProcessTimes.side_effect = times
        kernel.K32GetProcessMemoryInfo.side_effect = memory
        with (
            patch.object(c, "WinDLL", return_value=kernel, create=True),
            patch.object(c, "get_last_error", return_value=18, create=True),
        ):
            metrics = Windows()
            self.assertEqual(
                metrics.tree(2), {2: Process(102, 0.5, 22, 333), 3: Process(103, 0.5, 22, 333)}
            )
            self.assertEqual(kernel.CloseHandle.call_count, 3)
            kernel.K32GetProcessMemoryInfo.side_effect = None
            with self.assertRaises(OSError):
                metrics.process(4)
            kernel.CloseHandle.assert_called_with(104)

    def test_descendants_excludes_siblings_and_terminates_cycles(self):
        entries = [(1, 5), (2, 1), (3, 1), (4, 3), (5, 4), (6, 2)]
        self.assertEqual(descendants(3, entries), {1, 2, 3, 4, 5, 6})
        self.assertEqual(descendants(2, entries), {2, 6})

    def test_cpu_normalization_uses_elapsed_and_sum_across_children(self):
        before = {1: process(100), 2: process(3)}
        after = {1: process(100.25), 2: process(3.75, 4)}
        row = measure(1, before, after, 2, 8)
        self.assertEqual(row["cpu_percent"], 6.25)
        self.assertEqual(row["one_core_percent"], 50)
        self.assertEqual(row["memory_bytes"], 5 * 2**20)
        self.assertEqual(row["secondary_bytes"], 10 * 2**20)
        self.assertFalse(row["tree_changed"])

    def test_pid_reuse_clock_and_discontinuity(self):
        before = {1: process(100), 2: process(50)}
        for after in ({1: process(1, start=2)}, {1: process(2)}, {}):
            with self.assertRaises(ValueError):
                measure(1, before, after, 1, 2)
        with self.assertRaises(ValueError):
            measure(1, before, before, 0, 2)
        row = measure(1, before, {1: process(101), 2: process(0.2, start=2)}, 1, 2)
        self.assertTrue(row["tree_changed"])
        self.assertAlmostEqual(row["cpu_percent"], 60)
        gone = measure(1, before, {1: process(101)}, 1, 2)
        self.assertTrue(gone["tree_changed"])
        self.assertEqual(gone["cpu_percent"], 50)

    def test_warmup_and_samples(self):
        clock = Clock()
        source = Stub([{1: process(i)} for i in range(6)])
        output = io.StringIO()
        capture(source, 1, output, 120, 2, 2, 8, clock.now, clock.wait)
        rows = list(csv.DictReader(io.StringIO(output.getvalue())))
        self.assertEqual(clock.t, 244)
        self.assertEqual([r["trial"] for r in rows], ["1", "1", "2", "2"])
        self.assertEqual([float(r["cpu_percent"]) for r in rows], [12.5] * 4)

    def test_median_p95_and_maximum(self):
        rows = []
        for trial in range(1, 4):
            for i in range(1, 301):
                before = {1: process(0)}
                after = {1: process(0.02, trial * i)}
                row = measure(1, before, after, 1, 4)
                rows.append(dict(trial=trial, sample=i, **row))
        summary = summarize(rows)
        self.assertEqual(summary["p95_max_mib"], 285 * 3)
        self.assertEqual(summary["trials"][1]["median_mib"], 301)
        self.assertAlmostEqual(summary["cpu_mean"], 0.5)
        self.assertTrue(summary["complete"])
        self.assertFalse(summarize(rows[:-1])["complete"])
        self.assertFalse(summarize([dict(r, tree_changed=1) for r in rows])["complete"])
        self.assertFalse(summarize([dict(r, interval=1.8) for r in rows])["complete"])

    def test_bad_conditions(self):
        for content in ("[]", '{"machine":""}', '{"machine":true}', "{}"):
            with tempfile.TemporaryDirectory() as td, self.assertRaises(ValueError):
                path = Path(td) / "conditions.json"
                path.write_text(content)
                conditions(path)

    def test_thresholds_and_matching(self):
        meta = dict(
            app="pico",
            scenario="vc5",
            warmup=120,
            system="Darwin",
            logical_cpus=8,
            conditions=dict(build="pico-release", voice_processing="default", machine="fixture"),
        )
        summary = dict(p95_max_mib=50, cpu_mean=1, complete=True)
        baseline = dict(meta, app="discord", conditions=dict(meta["conditions"], build="discord-stable"))
        ref = dict(summary, p95_max_mib=500)
        self.assertEqual(compare(meta, summary, baseline, ref), {"P02": "PASS", "P04": "PASS"})
        self.assertEqual(compare(meta, summary)["P02"], "BLOCKED")
        self.assertEqual(compare(meta, dict(summary, cpu_mean=1.1))["P04"], "FAIL")
        self.assertEqual(compare(meta, summary, baseline, dict(ref, p95_max_mib=499))["P02"], "FAIL")
        self.assertEqual(
            compare(meta, dict(summary, p95_max_mib=51), baseline, dict(ref, p95_max_mib=1000))["P02"],
            "FAIL",
        )
        self.assertEqual(
            compare(dict(meta, scenario="vc10"), dict(summary, p95_max_mib=75)), {"P03": "PASS"}
        )
        self.assertEqual(compare(dict(meta, scenario="idle-hidden"), summary), {"P01": "FAIL"})
        for bad in (dict(meta, warmup=0), dict(meta, conditions=None), dict(meta, app="poc")):
            with self.assertRaises(ValueError):
                compare(bad, summary)
        for bad in (
            dict(baseline, scenario="vc2"),
            dict(baseline, system="Windows"),
            dict(baseline, conditions=dict(meta["conditions"], machine="other")),
        ):
            with self.assertRaises(ValueError):
                compare(meta, summary, bad, ref)
        with self.assertRaises(ValueError):
            compare(meta, dict(summary, complete=False))

    @unittest.skipUnless(sys.platform in {"darwin", "win32"}, "requires native metrics")
    def test_native_cpu_and_child_enumeration(self):
        metrics = reader()
        pid = os.getpid()
        first = metrics.tree(pid)[pid]
        started = time.process_time()
        while time.process_time() - started < 0.06:
            pass
        second = metrics.tree(pid)[pid]
        self.assertAlmostEqual(second.cpu - first.cpu, time.process_time() - started, delta=0.025)
        with subprocess.Popen([sys.executable, "-c", "import time; time.sleep(0.6)"]) as child:
            time.sleep(0.1)
            tree = metrics.tree(pid)
            self.assertIn(child.pid, tree)
            self.assertGreater(tree[pid].memory, 0)
            self.assertGreater(tree[pid].secondary, 0)

    @unittest.skipUnless(sys.platform in {"darwin", "win32"}, "requires native metrics")
    def test_smoke_cli(self):
        with tempfile.TemporaryDirectory() as td, redirect_stdout(io.StringIO()):
            out = Path(td) / "sample"
            args = [
                "sample",
                "--out",
                str(out),
                "--app",
                "poc",
                "--scenario",
                "smoke",
                "--pid",
                str(os.getpid()),
                "--seconds",
                "1",
                "--trials",
                "1",
                "--warmup",
                "0",
            ]
            main(args)
            self.assertTrue((out / "summary.md").is_file())
            self.assertIn("memory_bytes", (out / "samples.csv").read_text())
            self.assertEqual(json.loads((out / "environment.json").read_text())["app"], "poc")
            with self.assertRaises(FileExistsError):
                main(args)
            with self.assertRaises(ValueError):
                main(["compare", str(out)])
