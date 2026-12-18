"""Reduce externally collected frame, timing and shutdown observations, or size a ZIP."""

import argparse
import csv
import math
from pathlib import Path
from statistics import mean, median
import sys
import zipfile

from measure import MIB, p95


def number(value, zero_allowed=False):
    parsed = float(value)
    if not math.isfinite(parsed) or parsed < 0 or (parsed == 0 and not zero_allowed):
        raise ValueError("invalid measurement")
    return parsed


def frames(milliseconds):
    if len(milliseconds) < 100:
        raise ValueError("need at least 100 frames to resolve a 1% low")
    worst = sorted(milliseconds, reverse=True)[: math.ceil(len(milliseconds) / 100)]
    return {"mean_fps": 1000 / mean(milliseconds), "one_percent_low": 1000 / mean(worst)}


def series(rows):
    data = {a: {i: [] for i in range(1, 6)} for a in ("off", "discord", "pico")}
    for row in rows:
        data[row["app"]][int(row["trial"])].append(number(row["frame_ms"]))
    return {a: [frames(run) for run in trials.values()] for a, trials in data.items()}


def game(rows):
    groups = series(rows)
    lines = [
        "| Mode | Metric | Trials, FPS | Median | Max deviation | Drop vs off |",
        "|---|---|---|---|---|---|",
    ]
    noisy, failed = False, False
    for metric in ("mean_fps", "one_percent_low"):
        baseline = median(t[metric] for t in groups["off"])
        for app, trials in groups.items():
            values = [t[metric] for t in trials]
            center = median(values)
            deviation = max(abs(v - center) for v in values) / center
            loss = (baseline - center) / baseline
            noisy |= deviation > 0.01 + 1e-12
            failed |= app == "pico" and loss > 0.01 + 1e-12
            listing = ", ".join(f"{v:.3f}" for v in values)
            lines.append(
                f"| {app} | {metric} | {listing} | {center:.3f} | {deviation:.3%} | {loss:.3%} |"
            )
    return "BLOCKED" if noisy else ("FAIL" if failed else "PASS"), "\n".join(lines)


def timings(gate, rows):
    values = [number(r["ms"]) for r in rows]
    if not values or (gate == "P07" and len(values) != 10):
        raise ValueError("missing data or wrong number of startup measurements")
    limit = {"P06": 150, "P07": 1000, "P08": 67}[gate]
    state = "PASS" if p95(values) <= limit else "FAIL"
    return state, f"{len(values)} samples. Median {median(values):.3f} ms, p95 {p95(values):.3f} ms."


def video(rows):
    if not rows:
        raise ValueError("no stop events")
    release = [number(r["released_ms"], True) for r in rows]
    idle = [
        number(r[k], True)
        for r in rows
        for k in ("unwatched_bytes", "unwatched_decode_frames", "active_resources")
    ]
    state = "PASS" if max(release) <= 60000 and not any(idle) else "FAIL"
    return (
        state,
        f"{len(rows)} observations. Worst release {max(release):.3f} ms. Idle counters zero: {not any(idle)}.",
    )


def package(path):
    if not zipfile.is_zipfile(path):
        raise ValueError("expected a ZIP package")
    with zipfile.ZipFile(path) as archive:
        if not any(i.file_size and not i.is_dir() for i in archive.infolist()):
            raise ValueError("empty package")
    size = path.stat().st_size
    return "PASS" if size <= 20 * MIB else "FAIL", f"{size} bytes ({size / MIB:.4f} MiB)."


def evaluate(gate, path):
    if gate == "P10":
        return package(path)
    with path.open(encoding="utf-8-sig", newline="") as stream:
        rows = list(csv.DictReader(stream))
    if gate == "P05":
        return game(rows)
    if gate == "P09":
        return video(rows)
    return timings(gate, rows)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gate", choices=[f"P{i:02}" for i in range(5, 11)])
    parser.add_argument("input", type=Path)
    args = parser.parse_args(argv)
    state, output = evaluate(args.gate, args.input)
    print(f"# Numerical check for this input only · {args.gate} {state}\n\n{output}")
    return 0 if state == "PASS" else 1


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (KeyError, OSError, TypeError, ValueError, zipfile.BadZipFile) as exc:
        sys.exit(f"Evaluation unavailable: {exc}")
