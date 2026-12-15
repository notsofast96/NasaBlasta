#!/usr/bin/env python3
"""Rough answers about an idea from one launch: LARP_TRY switches it on and
off every 3 s while the game runs, so both sides share the launch (tic-de2e).

  ./linux/try.py nothing,no-gpu               # balcony, ultra performance
  ./linux/try.py --mode native no-pixels
  ./linux/try.py --save play-1212 --script linux/bench/<script>.txt no-gpu
  ./linux/try.py --read <run folder>          # an earlier run again
"""
import argparse, datetime, glob, os, re, statistics as st, subprocess, sys, threading, time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
RUNS = os.path.expanduser("~/.local/share/minixs/bench/runs")
P1 = dict(p.split("=", 1) for p in os.environ.get("MINIXS_GPU_SERIALS", "").split() if "=" in p).get("p1", "").lower()  # p1's serial
STRETCH, SETTLE = 3.0, 0.4
RE_STRETCH = re.compile(r"^(\S+Z).*tryout: stretch (\d+) (\S+): (\d+) frames, mean ([\d.]+) ms, median ([\d.]+) ms(?:, (\d+) draws)?")
RE_TIME = re.compile(r"^(\S+Z) ")


def busy_file():
    for f in glob.glob("/sys/bus/pci/devices/*/unique_id"):
        if open(f).read().strip().lower().removeprefix("0x") == P1:
            return os.path.join(os.path.dirname(f), "gpu_busy_percent")


def when(stamp):
    return datetime.datetime.fromisoformat(stamp.replace("Z", "+00:00")).timestamp()


def launch(a):
    label = "try-" + a.ideas.replace(",", "-")
    samples, done = [], threading.Event()
    path = busy_file()

    def sample():
        while path and not done.wait(0.1):
            try:
                samples.append((time.time(), int(open(path).read())))
            except (OSError, ValueError):
                pass

    threading.Thread(target=sample, daemon=True).start()
    cmd = [f"{ROOT}/linux/bench.sh", "--no-card-times", "--script", a.script, "--save", a.save]
    cmd += ["--set", f"upscaler_mode={a.mode}", label]
    r = subprocess.run(cmd, env={**os.environ, "LARP_TRY": a.ideas}, capture_output=True, text=True)
    done.set()
    found = re.search(r"^Run (.*?): (/.*)$", r.stdout, re.M)
    if not found:
        sys.exit(r.stdout + r.stderr)
    out = found[2]
    with open(f"{out}/busy.txt", "w") as f:
        f.writelines(f"{t:.2f} {b}\n" for t, b in samples)
    print(f"Run {found[1]}: {out}")
    return out


def read(out):
    lines = open(f"{out}/play.log", errors="replace").read().splitlines()
    begin = next((when(RE_TIME.match(l)[1]) for l in lines if "input script: " in l and l.rstrip().endswith(": measure")), None)
    if begin is None:
        sys.exit("the run never came to its measurement")
    busy = [tuple(map(float, l.split())) for l in open(f"{out}/busy.txt")] if os.path.exists(f"{out}/busy.txt") else []
    rows = []
    for l in lines:
        m = RE_STRETCH.match(l)
        if m and when(m[1]) - STRETCH >= begin:
            end = when(m[1])
            load = [b for t, b in busy if end - STRETCH + SETTLE <= t <= end]
            rows.append((int(m[2]), m[3], float(m[5]), st.mean(load) if load else float("nan"), int(m[7] or 0)))
    off = [r for r in rows if r[1] == "off"]
    if not off:
        sys.exit("no stretches were measured")
    print(f"{'idea':<12}{'fps':>7}{'frame':>10}{'change':>10}{'+-':>7}{'GPU':>6}{'draws':>8}  stretches")
    ms = st.mean(r[2] for r in off)
    print(f"{'off':<12}{1000 / ms:7.1f}{ms:7.2f} ms{'':>17}{st.mean(r[3] for r in off):5.0f}%{st.mean(r[4] for r in off):8.0f}  {len(off)}")
    by = {r[0]: r for r in rows}
    for idea in dict.fromkeys(r[1] for r in rows if r[1] != "off"):
        mine = [r for r in rows if r[1] == idea]
        # Each against the stretches without any on both its sides.
        change = []
        for r in mine:
            beside = [by[i][2] for i in (r[0] - 1, r[0] + 1) if i in by]
            if beside:
                change.append(r[2] - st.mean(beside))
        ms = st.mean(r[2] for r in mine)
        error = 2 * st.stdev(change) / len(change) ** 0.5 if len(change) > 1 else float("nan")
        print(f"{idea:<12}{1000 / ms:7.1f}{ms:7.2f} ms{st.mean(change):+7.2f} ms{error:7.2f}{st.mean(r[3] for r in mine):5.0f}%{st.mean(r[4] for r in mine):8.0f}  {len(mine)}")
    print(f"errors in the log: {sum(' ERROR ' in l for l in lines)}")


p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
p.add_argument("ideas", nargs="?", help="as LARP_TRY takes them (docs/environment-variables.md)")
p.add_argument("--mode", default="ultra performance", help="upscaler mode (default: ultra performance, where the CPU is the limit)")
p.add_argument("--save", default="home")
p.add_argument("--script", default=f"{ROOT}/linux/bench/try.txt")
p.add_argument("--read", metavar="FOLDER", help="read an earlier run again, launch nothing")
a = p.parse_args()
if not a.read and not a.ideas:
    p.error("name an idea")
read(a.read or launch(a))
