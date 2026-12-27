# Lacksan architecture lab

Experimental. Use a disposable, non-admin checkout with Python 3.11+, Rust 1.85+ and a working native linker. Run from the repository root. On Windows, use an x64 Rust MSVC toolchain with Visual Studio C++ Build Tools and the Windows SDK. Leave Explorer running.

| Command | Purpose |
| --- | --- |
| python architecture/cycle.py | Offline optimized build, correctness checks and paired benchmarks of existing source |
| python architecture/research.py --dry-run | Show the independent design brief |
| python architecture/research.py --cycles 1 | Ask a signed-in Codex CLI to invent, implement, validate and record one new design. Uses the configured account. |
| python architecture/research.py --cycles 3 | Repeat sequentially, stopping if source or successful evidence is missing |

The portfolio instructions also direct an existing agent session to perform this work directly. Run that session on a checkout containing these changes. Scheduling belongs to the operator's Codex installation. GitHub Actions only builds and measures on relevant pushes and manual dispatch. It has no model key. A standalone design run executes generated code, so use a disposable environment without personal data, unrelated repositories or privileged credentials. Review source before sharing or deployment. Remove the checkout to discard the lab.

## Using the Windows build

Open launcher.exe from a terminal. It reads conventional Start Menu Programs folders once, indexes .lnk names and accepts a prefix. Check the displayed path and type the number of a trusted shortcut to launch it. Enter at an empty prefix exits. Restart to refresh. No startup entry or settings changes. This console prototype lacks packaged-app enumeration, full search, accessibility integration and desktop hosting. The switcher is a simulation with no desktop hooks.

## Evidence and extension contract

Each run writes runs/<timestamp>/report.json, CSV trials and local builds. Trials 0 and 1 warm up. The next 20 alternate control and candidate order. Compare median, median absolute deviation, p95 and wins including one candidate preparation per batch. Promising requires 16 wins, over 10% lower median and better p95. This is a screening rule. Shared runners drift. No clock calibration, total process memory, disk, UI, user interaction or physical machine inference. Auxiliary bytes measure selected vector capacities only.

Launcher measures 96 synthetic prefix queries on already normalized names. Control scans and sorts all matches each time. Candidate sorts row IDs once and binary-searches, optionally narrowing by leading bits. Both return the first ten IDs in lexical order. The interactive program uses the plain index. The runner selects a third partition width using the first two results. The switcher compares 96 full sort-and-filter operations with maintaining recency order on visibility and focus events. Both produce every ordered list.

Add a standalone dependency-free Rust file in prototypes with a simple unique identifier as its stem. Include a root test named parity. The executable receives one integer size (16, 128 or 1024). Output exactly 22 CSV lines without a header. Each line has zero-based trial, preparation ns, baseline batch ns, candidate batch ns, operations and auxiliary bytes. Assert full result parity outside timing, alternate execution order, use black_box and include mandatory upkeep. Keep failed evidence. See prototypes/switcher.rs. For other units, design a separate benchmark before making a performance claim.

## Full shell investigation

Start with an interactive sidecar. Validate shortcut discovery, app activation, focus, keyboard navigation and stale entries. Add a taskbar, desktop surface and notification handling in independent increments. Keep the file browser and shell host separable. In a disposable supported Windows edition compare stock Explorer and the alternate host with identical profiles, workloads and snapshot restoration. Measure login to usable desktop, input to first paint, first launch, steady private bytes, CPU wakeups and crash recovery. Include multiple displays, high DPI, screen reader, IME and remote sessions. Reject regressions in compatibility. Physical work uses the existing guarded queue only.

Microsoft Shell Launcher edition requirements: https://learn.microsoft.com/windows/configuration/shell-launcher/
