#!/usr/bin/env python3
"""Run the search-keyword library (testdata/search-keywords.csv) as a
live regression: for every selected keyword, run `magnet search --json`,
record the exit code and how many returned titles literally contain every
query term, and check the row's `expect` value:

  results  -> exit 0 with at least one result
  empty    -> exit 1 with no results (filler from an index that cannot
              match must have been dropped by the title filter)
  either   -> record only, never fails (coverage differs per source)

Usage examples:

  # Smoke a subset against two sources:
  python3 scripts/test_keywords.py --source knaben,btgoogle \
      --category english --category no_match

  # Full library against the default sources, asserting expectations:
  python3 scripts/test_keywords.py --fail-fast=false

  # Record a snapshot without asserting (e.g. against a local Bitmagnet
  # Torznab endpoint), TSV to a file:
  python3 scripts/test_keywords.py --config ~/.config/magnet-cli/bitmagnet.toml \
      --source bitmagnet --limit 100 --no-assert --out snapshot.tsv

  # Resource-richness snapshot for one source: stderr ends with a
  # per-category summary (keywords/with-results/total/avg/median results,
  # capped by --limit). Run it once per source and compare categories:
  python3 scripts/test_keywords.py --source knaben --limit 100 \
      --no-assert --out knaben-richness.tsv

Exit codes: 0 = all expectations met (or --no-assert), 1 = a `results` /
`empty` expectation was violated, 2 = the runner itself could not proceed
(missing binary/CSV, invalid JSON from magnet).
"""

import argparse
import csv
import json
import statistics
import subprocess
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_CSV = REPO_ROOT / "testdata" / "search-keywords.csv"


class RunnerError(Exception):
    """The runner itself cannot proceed (exit 2), as opposed to a failed
    keyword expectation (exit 1)."""


def split_list(values):
    """Flatten repeated flags and comma-separated values into one list."""
    out = []
    for value in values or []:
        out.extend(part.strip() for part in value.split(",") if part.strip())
    return out


def title_contains(title, keyword):
    lowered = title.lower()
    return all(term in lowered for term in keyword.lower().split())


def run_keyword(binary, row, args):
    cmd = [binary]
    if args.config:
        cmd += ["--config", args.config]
    cmd += [
        "search",
        row["keyword"],
        "--json",
        "--limit",
        str(args.limit),
        "--timeout",
        str(args.timeout),
    ]
    for source in args.source:
        cmd += ["--source", source]
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="strict",
            timeout=args.timeout + 120,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {"exit": None, "results": 0, "matches": 0, "error": "runner timeout"}
    except FileNotFoundError:
        raise RunnerError(f"magnet binary not found: {binary}") from None

    results = 0
    matches = 0
    stdout = proc.stdout.strip()
    if stdout:
        try:
            payload = json.loads(stdout)
        except json.JSONDecodeError as exc:
            raise RunnerError(
                f"magnet --json output for {row['keyword']!r} is not JSON: {exc}"
            ) from exc
        if isinstance(payload, list):
            results = len(payload)
            matches = sum(
                1
                for item in payload
                if isinstance(item, dict)
                and title_contains(str(item.get("title", "")), row["keyword"])
            )
    return {"exit": proc.returncode, "results": results, "matches": matches, "error": ""}


def verdict(row, outcome):
    expect = row["expect"]
    if expect == "results":
        ok = outcome["exit"] == 0 and outcome["results"] >= 1
    elif expect == "empty":
        ok = outcome["exit"] == 1 and outcome["results"] == 0
    else:  # either
        ok = True
    return "PASS" if ok else "FAIL"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", default="magnet", help="magnet executable (default: magnet)")
    parser.add_argument("--csv", default=str(DEFAULT_CSV), help="keyword library CSV")
    parser.add_argument(
        "--category",
        action="append",
        default=[],
        help="only run these categories (repeatable, comma-separated allowed)",
    )
    parser.add_argument(
        "--source",
        action="append",
        default=[],
        help="only search these sources (repeatable, comma-separated allowed)",
    )
    parser.add_argument("--config", default="", help="magnet --config path")
    parser.add_argument("--limit", type=int, default=20, help="per-keyword --limit")
    parser.add_argument("--timeout", type=int, default=15, help="per-provider --timeout seconds")
    parser.add_argument(
        "--no-assert",
        action="store_true",
        help="record outcomes without failing on violated expectations",
    )
    parser.add_argument(
        "--out",
        default="",
        help="write the TSV report to this file instead of stdout",
    )
    parser.add_argument(
        "--no-summary",
        action="store_true",
        help="suppress the per-category richness summary on stderr",
    )
    args = parser.parse_args(argv)
    args.category = split_list(args.category)
    args.source = split_list(args.source)

    try:
        # newline="" + explicit utf-8: CJK keywords reach magnet byte-exact.
        with open(args.csv, encoding="utf-8", newline="") as handle:
            rows = list(csv.DictReader(handle))
    except OSError as exc:
        print(f"error: cannot read keyword CSV: {exc}", file=sys.stderr)
        return 2
    if rows:
        expected_fields = ["category", "keyword", "purpose", "expect"]
        if list(rows[0].keys()) != expected_fields:
            print(f"error: CSV header must be {','.join(expected_fields)}", file=sys.stderr)
            return 2
    if args.category:
        rows = [row for row in rows if row["category"] in args.category]

    lines = ["category\tkeyword\texpect\texit\tresults\ttitle_contains\tverdict"]
    failures = 0
    richness = {}
    for row in rows:
        try:
            outcome = run_keyword(args.binary, row, args)
        except RunnerError as exc:
            print(f"error: {exc}", file=sys.stderr)
            return 2
        status = verdict(row, outcome)
        if status == "FAIL":
            failures += 1
        exit_text = "-" if outcome["exit"] is None else str(outcome["exit"])
        lines.append(
            "\t".join(
                [
                    row["category"],
                    row["keyword"],
                    row["expect"],
                    exit_text,
                    str(outcome["results"]),
                    str(outcome["matches"]),
                    status,
                ]
            )
        )
        richness.setdefault(row["category"], []).append(outcome["results"])
        print(f"... {row['keyword']}: exit={exit_text} results={outcome['results']}", file=sys.stderr)

    report = "\n".join(lines) + "\n"
    if args.out:
        Path(args.out).write_text(report, encoding="utf-8")
    else:
        sys.stdout.write(report)
    if not args.no_summary and richness:
        print(
            f"# richness summary (results capped by --limit {args.limit})",
            file=sys.stderr,
        )

        def summarize(label, values):
            print(
                f"category={label} keywords={len(values)} "
                f"with_results={sum(1 for v in values if v > 0)} "
                f"total_results={sum(values)} "
                f"avg_results={sum(values) / len(values):.2f} "
                f"median_results={statistics.median(values)}",
                file=sys.stderr,
            )

        overall = []
        for category in sorted(richness):
            summarize(category, richness[category])
            overall.extend(richness[category])
        summarize("ALL", overall)
    print(
        f"selected={len(rows)} failures={failures} no_assert={args.no_assert}",
        file=sys.stderr,
    )
    return 1 if failures and not args.no_assert else 0


if __name__ == "__main__":
    sys.exit(main())
