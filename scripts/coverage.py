#!/usr/bin/env python3
"""Says how much of src/ the tests run, and fails when a folder is under its floor. Standard library only.

    cargo llvm-cov --json --output-path coverage.json && scripts/coverage.py coverage.json

The floors are in .github/coverage.json, in percent of lines. They are there so that code without a test is noticed,
not to be chased: a test that only runs lines is worse than none. With --base, the same file from before the change,
a floor may only go down with a reason, which stays in the file:

    "lowered": [{"folder": "src/web", "from": 92.0, "to": 90.0, "reason": "the new page is tested in a browser, which is not counted"}]
"""

import argparse
import json
import math
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FLOORS = ".github/coverage.json"
# So that a run that goes another way through some retry does not fail.
SLACK = 0.3


def measure(report):
    """{folder: (lines run, lines)}, and the same for each file."""
    folders, files = {}, {}
    for file in report["data"][0]["files"]:
        path = Path(file["filename"])
        if not path.is_relative_to(ROOT / "src"):
            continue
        path = path.relative_to(ROOT)
        lines = file["summary"]["lines"]
        files[str(path)] = (lines["covered"], lines["count"])
        folder = "/".join(path.parts[:2]) if len(path.parts) > 2 else "src/*.rs"
        covered, count = folders.get(folder, (0, 0))
        folders[folder] = (covered + lines["covered"], count + lines["count"])
    return folders, files


def percent(pair):
    return 100 * pair[0] / pair[1] if pair[1] else 100.0


def problems(folders, now, base):
    found = []
    reasons = {(entry["folder"], entry.get("from"), entry["to"]): entry.get("reason", "") for entry in now.get("lowered", [])}
    for folder, floor in now["floors"].items():
        if folder not in folders:
            found.append(f"{folder} has a floor in {FLOORS}, and no code. Take its line away.")
            continue
        covered, count = folders[folder]
        if percent(folders[folder]) < floor:
            short = math.ceil(count * floor / 100) - covered
            found.append(
                f"{folder}: tests run {percent(folders[folder]):.1f}% of its lines, and the floor is {floor}%. That is {short} "
                f"lines that no test runs. Test what they do; or, if a test would prove nothing, lower the floor in "
                f'{FLOORS} and add to its "lowered" list the folder, the floor it had, the new one and the reason.'
            )
    for folder, was in base.get("floors", {}).items():
        floor = now["floors"].get(folder, 0)
        if floor < was and folder in folders and not reasons.get((folder, was, floor), "").strip():
            found.append(
                f'The floor of {folder} goes from {was}% down to {floor}%, without a reason. Add {{"folder": "{folder}", '
                f'"from": {was}, "to": {floor}, "reason": "…"}} to "lowered" in {FLOORS}.'
            )
    return found


def summary(folders, files, now):
    floors = now["floors"]
    lines = ["## Lines that the tests run", "", "| | Run | Lines | Floor |", "|---|--:|--:|--:|"]
    for folder, pair in sorted(folders.items(), key=lambda item: (item[0] not in floors, item[0])):
        floor = f"{floors[folder]}%" if folder in floors else ""
        lines.append(f"| `{folder}` | {percent(pair):.1f}% | {pair[1]} | {floor} |")
    lines += ["", "Where the most lines are not run:", "", "| | Not run | Run |", "|---|--:|--:|"]
    worst = sorted(files.items(), key=lambda item: item[1][0] - item[1][1])[:15]
    lines += [f"| `{name}` | {pair[1] - pair[0]} | {percent(pair):.0f}% |" for name, pair in worst]
    higher = {
        folder: math.floor((percent(folders[folder]) - SLACK) * 10) / 10 for folder in floors if folder in folders
    }
    if any(higher[folder] >= floors[folder] + 1 for folder in higher):
        lines += ["", f"The floors can go up. In `{FLOORS}`:", "", "```json", json.dumps(higher, indent=2), "```"]
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description="Compares coverage with its floors.")
    parser.add_argument("report", type=Path, help="what `cargo llvm-cov --json` wrote")
    parser.add_argument("--base", type=Path, help="the floors before this change")
    arguments = parser.parse_args()
    now = json.loads((ROOT / FLOORS).read_text())
    base = json.loads(arguments.base.read_text()) if arguments.base else {}
    folders, files = measure(json.loads(arguments.report.read_text()))
    text = summary(folders, files, now)
    found = problems(folders, now, base)
    if found:
        text += "\n### Not enough\n\n" + "".join(f"- {problem}\n" for problem in found)
    print(text)
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a") as file:
            file.write(text)
    for problem in found:
        if os.environ.get("GITHUB_ACTIONS"):
            print(f"::error title=Coverage::{problem}")
    sys.exit(1 if found else 0)


if __name__ == "__main__":
    main()
