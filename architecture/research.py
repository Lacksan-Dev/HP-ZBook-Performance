"""Run one or more independent Codex research cycles in a disposable checkout."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import time

root = Path(__file__).resolve().parent
parser = argparse.ArgumentParser()
parser.add_argument("--cycles", type=int, choices=range(1, 13), default=1)
parser.add_argument("--dry-run", action="store_true")
args = parser.parse_args()
prompt = (root/"RESEARCH.md").read_text()
if args.dry_run:
    print(prompt)
    raise SystemExit(0)
codex = shutil.which("codex")
if not codex:
    raise SystemExit("An authenticated Codex CLI is required for open-ended design.")
for i in range(args.cycles):
    before = set((root/"prototypes").glob("*.rs"))
    start = time.time_ns()
    subprocess.run([codex, "exec", "--sandbox", "workspace-write", "-"],
                   input=prompt, cwd=root.parent, text=True, check=True, timeout=3600)
    added = set((root/"prototypes").glob("*.rs")) - before
    reports = [p for p in (root/"runs").glob("*/report.json")
               if p.stat().st_mtime_ns >= start]
    if not added or not reports:
        raise SystemExit("Cycle incomplete: missing new source or report.")
    data = json.loads(max(reports,key=lambda p:p.stat().st_mtime_ns).read_text())
    if not data.get("complete") or any(p.stem not in data["extensions"] for p in added):
        raise SystemExit("Cycle incomplete: inspect trial evidence.")
