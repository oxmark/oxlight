#!/usr/bin/env python3
"""Run two Oxlight benchmark executables in alternating order."""

import argparse
import csv
import statistics
import subprocess
import sys
from collections import defaultdict
from pathlib import Path


def run(binary, destination):
    result = subprocess.run([str(binary.resolve())], check=True, text=True, capture_output=True)
    if destination is not None:
        destination.write_text(result.stdout, encoding="utf-8")
    samples = defaultdict(list)
    sizes = {}
    for row in csv.DictReader(result.stdout.splitlines(), delimiter="\t"):
        name = row["workload"]
        sizes[name] = int(row["bytes"])
        samples[name].append(float(row["ns/op"]))
    if not samples or any(len(values) != 5 for values in samples.values()):
        raise ValueError(f"{binary} did not emit five release samples per workload")
    return sizes, {name: statistics.median(values) for name, values in samples.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--pairs", type=int, default=6)
    parser.add_argument("--raw-dir", type=Path, help="save the raw TSV for every run")
    args = parser.parse_args()
    if args.pairs < 2:
        parser.error("--pairs must be at least 2")
    if args.raw_dir is not None:
        args.raw_dir.mkdir(parents=True, exist_ok=True)

    runs = {"before": [], "after": []}
    sizes = None
    for pair in range(1, args.pairs + 1):
        print(f"Pair {pair}/{args.pairs}", file=sys.stderr, flush=True)
        order = ("before", "after") if pair % 2 else ("after", "before")
        for name in order:
            destination = args.raw_dir / f"{pair:02d}-{name}.tsv" if args.raw_dir else None
            current_sizes, samples = run(getattr(args, name), destination)
            if sizes is None:
                sizes = current_sizes
            if current_sizes != sizes:
                raise ValueError("Benchmark binaries must run the same workloads and input sizes")
            runs[name].append(samples)

    print("| Workload | Input bytes | Before (ms) | After (ms) | Speedup | Pair range |")
    print("| --- | ---: | ---: | ---: | ---: | ---: |")
    for workload, size in sizes.items():
        before = [run[workload] for run in runs["before"]]
        after = [run[workload] for run in runs["after"]]
        ratios = [base / candidate for base, candidate in zip(before, after)]
        before_ms = statistics.median(before) / 1_000_000
        after_ms = statistics.median(after) / 1_000_000
        print(
            f"| `{workload}` | {size:,} | {before_ms:.4f} | {after_ms:.4f} | "
            f"{statistics.median(ratios):.2f}× | {min(ratios):.2f}–{max(ratios):.2f}× |"
        )


if __name__ == "__main__":
    main()
