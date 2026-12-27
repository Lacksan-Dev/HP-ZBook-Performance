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


def measure(exe, size, bits=None):
    raw = run(exe, str(size)) if bits is None else run(exe, "bench", str(size), str(bits))
    (OUT / f"{exe.stem}-{size}-{bits}.csv").write_text(
        "trial,build_ns,baseline_ns,candidate_ns,queries,aux_bytes\n" + raw)
    rows = [list(map(int, row)) for row in csv.reader(raw.splitlines())]
    if len(rows) != 22 or any(len(r)!=6 or r[0]!=i or r[1]<0 or min(r[2:5])<=0 or r[5]<0
                               for i,r in enumerate(rows)):
        raise ValueError("Incomplete or invalid trial")
    _, build, scan, index, count, memory = zip(*rows[2:])
    cold = [a+b for a,b in zip(build,index)]
    wins = sum(a < b for a,b in zip(cold,scan))
    result = dict(prototype=exe.stem, rows=size, bits=bits, queries=count[0], aux_bytes=max(memory),
                  baseline_ns=stats(scan), candidate_ns=stats(index), build_ns=stats(build),
                  combined_ns=stats(cold), wins=wins,
                  status="promising" if wins>=16 and median(cold)<.9*median(scan)
                  and stats(cold)["p95"]<stats(scan)["p95"] else "inconclusive")
    print(exe.stem, size, bits, median(scan), median(index), median(cold), wins, result["status"])
    return result


def main():
    OUT.mkdir(parents=True)
    source = ROOT / "launcher.rs"
    report = dict(os=platform.system(), version=platform.version(),
                  arch=platform.machine(), scope="synthetic user-mode workloads",
                  source=hashlib.sha256(source.read_bytes()).hexdigest(), trials=[])
    try:
        report["compiler"] = run("rustc", "-Vv")
        exe, tests = [OUT/(s+EXT) for s in ("launcher","tests")]
        flags = ["rustc", "--edition=2021", "-O", source, "-o"]
        run(*flags, tests, "--test")
        report["tests"] = run(tests)
        run(*flags, exe)
        print("prototype rows bits baseline_ns candidate_ns build_plus_candidate_ns wins status")
        for size in (128, 2048, 16384):
            # Compare one global index with a coarse directory. Refine if
            # partitioning helps, or shrink the directory if it costs more.
            a,b = [measure(exe,size,k) for k in (0,8)]
            next_bits = 12 if b["combined_ns"]["median"] < a["combined_ns"]["median"] else 4
            report["trials"].extend([a,b,measure(exe,size,next_bits)])
        report["extensions"] = {}
        failures = []
        for path in sorted((ROOT/"prototypes").glob("*.rs")):
            entry = {"source": hashlib.sha256(path.read_bytes()).hexdigest()}
            report["extensions"][path.stem] = entry
            try:
                binary = OUT/("lab_"+path.stem+EXT)
                run(*flags[:3], path, "-o", tests, "--test")
                entry["tests"] = run(tests)
                if "test parity ... ok" not in entry["tests"]:
                    raise ValueError("Missing parity test")
                run(*flags[:3], path, "-o", binary)
                for size in (16, 128, 1024):
                    report["trials"].append(measure(binary, size))
            except (ValueError, subprocess.SubprocessError) as exc:
                print(path.name, getattr(exc,"stdout",""))
                entry["error"] = type(exc).__name__
                failures.append(path.name)
        report["complete"] = not failures
        if failures:
            raise RuntimeError(f"Failed experiments: {failures}")
    except subprocess.CalledProcessError as exc:
        print(exc.stdout)
        report["error"] = f"command failed with {exc.returncode}"
        raise
    finally:
        (OUT/"report.json").write_text(json.dumps(report,indent=2))
        print(OUT)


if __name__ == "__main__":
    main()
