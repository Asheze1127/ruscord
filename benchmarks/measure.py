"""Sample a process tree or compare existing measurements. See README.md."""

import argparse
import csv
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import platform
import statistics
import sys
import time

from process_metrics import reader

MIB = 2**20
SCENARIOS = (
    "idle-visible",
    "idle-hidden",
    "vc2",
    "vc5",
    "vc10",
    "share",
    "game",
    "endurance",
    "network",
    "smoke",
)
COLUMNS = (
    "trial",
    "sample",
    "interval",
    "processes",
    "tree_changed",
    "memory_bytes",
    "secondary_bytes",
    "cpu_seconds",
    "one_core_percent",
    "cpu_percent",
)
REQUIRED = {
    "build",
    "machine",
    "cpu",
    "gpu",
    "ram",
    "drivers",
    "power",
    "network",
    "audio",
    "cache",
    "background",
    "input",
    "workload",
    "voice_processing",
}


def measure(pid, before, after, elapsed, cores):
    if pid not in after or after[pid].start != before[pid].start:
        raise ValueError("root process exited or was replaced")
    if elapsed <= 0 or cores <= 0:
        raise ValueError("invalid CPU clock")
    changed = before.keys() != after.keys()
    cpu = 0
    for child, proc in after.items():
        old = before.get(child)
        if old is None or old.start != proc.start:
            changed = True
            cpu += proc.cpu
        else:
            if old.cpu > proc.cpu:
                raise ValueError("CPU clock went backwards")
            cpu += proc.cpu - old.cpu
    one_core = 100 * cpu / elapsed
    return dict(
        interval=elapsed,
        processes=len(after),
        tree_changed=int(changed),
        memory_bytes=sum(p.memory for p in after.values()),
        secondary_bytes=sum(p.secondary for p in after.values()),
        cpu_seconds=cpu,
        one_core_percent=one_core,
        cpu_percent=one_core / cores,
    )


def capture(source, pid, output, warmup, seconds, trials, cores, clock=time.monotonic, wait=time.sleep):
    writer = csv.DictWriter(output, fieldnames=COLUMNS)
    writer.writeheader()
    root_start = None
    for trial in range(1, trials + 1):
        wait(warmup)
        before = source.tree(pid)
        if root_start is not None and root_start != before[pid].start:
            raise ValueError("root process replaced between trials")
        root_start = before[pid].start
        start = previous = clock()
        for sample in range(1, seconds + 1):
            wait(max(0, start + sample - clock()))
            after = source.tree(pid)
            now = clock()
            row = measure(pid, before, after, now - previous, cores)
            writer.writerow(dict(trial=trial, sample=sample, **row))
            output.flush()
            before, previous = after, now


def p95(values):
    return sorted(values)[math.ceil(0.95 * len(values)) - 1]


def cpu_mean(rows):
    seconds = sum(r["interval"] for r in rows)
    return sum(r["cpu_percent"] * r["interval"] for r in rows) / seconds


def trial_summary(trial, rows):
    memory = [r["memory_bytes"] / MIB for r in rows]
    secondary = [r["secondary_bytes"] / MIB for r in rows]
    cpu = [r["cpu_percent"] for r in rows]
    return dict(
        trial=trial,
        samples=len(rows),
        median_mib=statistics.median(memory),
        p95_mib=p95(memory),
        secondary_median_mib=statistics.median(secondary),
        secondary_p95_mib=p95(secondary),
        cpu_mean=cpu_mean(rows),
        cpu_median=statistics.median(cpu),
        cpu_p95=p95(cpu),
    )


def summarize(rows):
    if not rows:
        raise ValueError("no samples")
    groups = {}
    for row in rows:
        if row["interval"] <= 0 or row["memory_bytes"] <= 0:
            raise ValueError("invalid sample")
        groups.setdefault(row["trial"], []).append(row)
    trials = [trial_summary(k, v) for k, v in groups.items()]
    complete = (
        list(groups) == [1, 2, 3]
        and all([r["sample"] for r in group] == list(range(1, 301)) for group in groups.values())
        and all(0.9 <= r["interval"] <= 1.1 and not r["tree_changed"] for r in rows)
    )
    return dict(
        trials=trials,
        p95_max_mib=max(t["p95_mib"] for t in trials),
        cpu_mean=cpu_mean(rows),
        complete=complete,
    )


def check_conditions(data):
    if not isinstance(data, dict) or set(data) != REQUIRED:
        raise ValueError("fill in every key in conditions.example.json")
    if not all(isinstance(v, str) and v.strip() and v.strip() != "TODO" for v in data.values()):
        raise ValueError("each condition must be a descriptive string")
    return data


def conditions(path):
    return check_conditions(json.loads(path.read_text(encoding="utf8")))


def validate(meta, summary, expected):
    if meta["app"] != expected or not meta.get("conditions"):
        raise ValueError(f"expected {expected} with study conditions")
    if meta["warmup"] < 120 or not summary["complete"]:
        raise ValueError("incomplete run, timing anomaly or process tree changed")


def profile(meta):
    relevant = ("scenario", "system", "release", "arch", "logical_cpus", "sizes")
    shared = {k: v for k, v in meta["conditions"].items() if k not in {"build", "voice_processing"}}
    return [meta.get(k) for k in relevant] + [shared]


def compare(meta, summary, baseline=None, reference=None):
    """Numerical gate for this scenario only; real-world controls require human review."""
    validate(meta, summary, "pico")
    ram = summary["p95_max_mib"]
    if meta["scenario"] in {"idle-visible", "idle-hidden"}:
        return {"P01": "PASS" if ram <= 15 else "FAIL"}
    if meta["scenario"] == "vc10":
        return {"P03": "PASS" if ram <= 75 else "FAIL"}
    if meta["scenario"] != "vc5":
        raise ValueError("P01–P04 require idle-visible, idle-hidden, vc5 or vc10")
    memory = "FAIL" if ram > 50 else "BLOCKED"
    if baseline is not None:
        validate(baseline, reference, "discord")
        if profile(meta) != profile(baseline):
            raise ValueError("Pico and Discord conditions differ")
        memory = "PASS" if ram <= 50 and 10 * ram <= reference["p95_max_mib"] else "FAIL"
    return {"P02": memory, "P04": "PASS" if summary["cpu_mean"] <= 1 else "FAIL"}


def load(folder):
    meta = json.loads((folder / "environment.json").read_text(encoding="utf8"))
    if meta.get("conditions") is not None:
        check_conditions(meta["conditions"])
    with (folder / "samples.csv").open(encoding="utf8", newline="") as stream:
        rows = [{k: float(row[k]) for k in COLUMNS} for row in csv.DictReader(stream)]
    if len(rows) != meta["seconds"] * meta["trials"]:
        raise ValueError("run ended before all samples were collected")
    if any(not math.isfinite(v) or v < 0 for row in rows for v in row.values()):
        raise ValueError("invalid numeric data")
    return meta, summarize(rows)


def render(meta, report):
    primary, secondary = meta["sizes"]
    lines = [
        f"# {meta['app']} · {meta['scenario']}",
        "",
        f"Memory in MiB ({primary}, {secondary}). CPU normalized over {meta['logical_cpus']} logical CPUs.",
        "",
        "| Trial | n | RAM median | RAM p95 | Secondary median | Secondary p95 | CPU mean % | CPU median % | CPU p95 % |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for t in report["trials"]:
        lines.append(
            "| {trial:g} | {samples} | {median_mib:.3f} | {p95_mib:.3f} | "
            "{secondary_median_mib:.3f} | {secondary_p95_mib:.3f} | {cpu_mean:.4f} | "
            "{cpu_median:.4f} | {cpu_p95:.4f} |".format(**t)
        )
    lines.extend(
        [
            "",
            f"Maximum trial p95 {report['p95_max_mib']:.3f} MiB. "
            f"Time-weighted mean CPU {report['cpu_mean']:.4f}%.",
            "See environment.json for settings and invocation. No release verdict.",
        ]
    )
    if not report["complete"] or meta["warmup"] < 120 or not meta.get("conditions"):
        lines.append(
            "Ineligible for release scoring. Check trial count, timing, process changes and conditions."
        )
    return "\n".join(lines) + "\n"


def sample(args, argv):
    source = reader()
    cores = os.cpu_count()
    if not cores:
        raise ValueError("logical CPU count unavailable")
    metadata = dict(
        app=args.app,
        scenario=args.scenario,
        pid=args.pid,
        warmup=args.warmup,
        seconds=args.seconds,
        trials=args.trials,
        logical_cpus=cores,
        sizes=source.sizes,
        system=platform.system(),
        release=platform.version(),
        arch=platform.machine(),
        conditions=conditions(args.conditions) if args.conditions else None,
        started_utc=datetime.now(timezone.utc).isoformat(),
        command=["python3", "benchmarks/measure.py", *argv],
    )
    args.out.mkdir(parents=True, exist_ok=False)
    (args.out / "environment.json").write_text(
        json.dumps(metadata, ensure_ascii=False, indent=2) + "\n", encoding="utf8"
    )
    with (args.out / "samples.csv").open("x", newline="", encoding="utf8") as stream:
        capture(source, args.pid, stream, args.warmup, args.seconds, args.trials, cores)
    summary = render(*load(args.out))
    (args.out / "summary.md").write_text(summary, encoding="utf8")
    print(summary)


def score(args):
    meta, summary = load(args.pico)
    baseline, reference = load(args.discord) if args.discord else (None, None)
    gates = compare(meta, summary, baseline, reference)
    print("# Numerical check for this run only\n")
    print(f"Pico {summary['p95_max_mib']:.3f} MiB, CPU {summary['cpu_mean']:.4f}%.")
    if "P02" in gates and reference:
        ratio = summary["p95_max_mib"] / reference["p95_max_mib"]
        print(f"Discord {reference['p95_max_mib']:.3f} MiB, Pico reduction {1 - ratio:.3%}.")
    for key, state in gates.items():
        print(f"- {key} {state}")
    return 0 if set(gates.values()) == {"PASS"} else 1


def bounded(low, high):
    def parse(value):
        n = int(value)
        if not low <= n <= high:
            raise argparse.ArgumentTypeError(f"expected {low}–{high}")
        return n

    return parse


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    run = commands.add_parser("sample")
    run.add_argument("--app", required=True, choices=["pico", "discord", "mumble", "poc"])
    run.add_argument("--scenario", required=True, choices=SCENARIOS)
    run.add_argument("--pid", required=True, type=bounded(1, 2**31 - 1))
    run.add_argument("--out", required=True, type=Path)
    run.add_argument("--conditions", type=Path)
    run.add_argument("--warmup", default=120, type=bounded(0, 3600))
    run.add_argument("--seconds", default=300, type=bounded(1, 86400))
    run.add_argument("--trials", default=3, type=bounded(1, 10))
    check = commands.add_parser("compare")
    check.add_argument("pico", type=Path)
    check.add_argument("--discord", type=Path)
    args = parser.parse_args(argv)
    if args.command == "compare":
        return score(args)
    sample(args, argv)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (KeyError, OSError, ValueError, TypeError) as exc:
        sys.exit(f"Measurement unavailable: {exc}")
