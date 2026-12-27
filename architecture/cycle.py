"""Offline lab. No privileged operations, no shell changes, no network."""
import csv
import hashlib
import json
import os
import platform
from pathlib import Path
from statistics import median
import subprocess
import time

ROOT = Path(__file__).resolve().parent
OUT = ROOT / "runs" / str(time.time_ns())
EXT = ".exe" if os.name == "nt" else ""


def run(*args):
    return subprocess.run(args, cwd=OUT, check=True, timeout=120,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          text=True).stdout


def stats(values):
    center = median(values)
    return {"median": center, "mad": median(abs(x-center) for x in values),
            "p95": sorted(values)[int(.95*len(values)-1e-9)]}


def measure(exe, size, bits):
    raw = run(exe, "bench", str(size), str(bits))
    (OUT / f"{size}-{bits}.csv").write_text(
        "trial,build_ns,scan_ns,index_ns,queries,index_bytes\n" + raw)
    rows = [list(map(int, row)) for row in csv.reader(raw.splitlines())]
    if len(rows) != 22 or any(len(r)!=6 or r[0]!=i or min(r[1:])<=0
                               for i,r in enumerate(rows)):
        raise ValueError("Incomplete or invalid trial")
    _, build, scan, index, count, memory = zip(*rows[2:])
    cold = [a+b for a,b in zip(build,index)]
    wins = sum(a < b for a,b in zip(cold,scan))
    result = dict(rows=size, bits=bits, queries=count[0], index_bytes=max(memory),
                  scan_ns=stats(scan), index_ns=stats(index), build_ns=stats(build),
                  combined_ns=stats(cold), wins=wins,
                  status="promising" if wins>=16 and median(cold)<.9*median(scan)
                  and stats(cold)["p95"]<stats(scan)["p95"] else "inconclusive")
    print(size, bits, median(scan), median(index), median(cold), wins, result["status"])
    return result


def main():
    OUT.mkdir(parents=True)
    source = ROOT / "launcher.rs"
    report = dict(os=platform.system(), version=platform.version(),
                  arch=platform.machine(), scope="synthetic shortcut prefix queries",
                  source=hashlib.sha256(source.read_bytes()).hexdigest(), trials=[])
    try:
        report["compiler"] = run("rustc", "-Vv")
        exe, tests = [OUT/(s+EXT) for s in ("launcher","tests")]
        flags = ["rustc", "--edition=2021", "-O", source, "-o"]
        run(*flags, tests, "--test")
        report["tests"] = run(tests)
        run(*flags, exe)
        print("rows bits scan_ns index_ns build_plus_index_ns wins status")
        for size in (128, 2048, 16384):
            # Compare one global index with a coarse directory. Refine if
            # partitioning helps, or shrink the directory if it costs more.
            a,b = [measure(exe,size,k) for k in (0,8)]
            next_bits = 12 if b["combined_ns"]["median"] < a["combined_ns"]["median"] else 4
            report["trials"].extend([a,b,measure(exe,size,next_bits)])
        report["complete"] = True
    except subprocess.CalledProcessError as exc:
        print(exc.stdout)
        report["error"] = f"command failed with {exc.returncode}"
        raise
    finally:
        (OUT/"report.json").write_text(json.dumps(report,indent=2))
        print(OUT)


if __name__ == "__main__":
    main()
