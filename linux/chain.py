#!/usr/bin/env python3
"""Which thread sets the frame time (tic-2ea5): walks back from the last
present over who woke whom, through all frames without a break (the title works
on several at once), and sums what that chain is made of.

  ./linux/chain.py                 # balcony, ultra performance, on p1
  ./linux/chain.py --read <folder> # an earlier recording again

The chain knows waits on Windows objects and on our translation. A thread that
polls memory or takes work from a list without a lock hides who it waits for.
Writes to ~/.local/share/minixs/waits/<time>/.
"""
import argparse, bisect, collections, glob, json, os, re, shutil, struct, subprocess, sys, time

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
BASE = os.path.expanduser("~/.local/share/minixs")
EXE = f"{ROOT}/target/x86_64-pc-windows-msvc/release/MiniXS.exe"
BLOCKS = {"wait", "timeout", "lock", "sleep", "translation"}
RE_SWITCH = re.compile(r"^\s*(\d+)/(\d+)\s+(\d+\.\d+):\s+PERF_RECORD_SWITCH\S*\s+(IN|OUT)")


def game():
    best = (0, None)
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            if open(f"/proc/{p}/cmdline", "rb").read().split(b"\0")[0].endswith(b"MiniXS.exe"):
                best = max(best, (len(os.listdir(f"/proc/{p}/task")), p))
        except OSError:
            pass
    return best[1]


def modules(pid):
    """Images in memory by their PE headers: Wine maps most without a file."""
    found = []
    with open(f"/proc/{pid}/mem", "rb", 0) as mem:
        for l in open(f"/proc/{pid}/maps"):
            f = l.split(None, 5)
            lo, hi = (int(x, 16) for x in f[0].split("-"))
            path = f[5].strip() if len(f) > 5 else ""
            try:
                mem.seek(lo)
                head = mem.read(0x1000) if "r" in f[1] else b""
                if head[:2] == b"MZ":
                    e = struct.unpack_from("<I", head, 0x3C)[0]
                    if head[e:e + 4] == b"PE\0\0":
                        size = struct.unpack_from("<I", head, e + 24 + 56)[0]
                        name, exports = os.path.basename(path), struct.unpack_from("<I", head, e + 24 + 112)[0]
                        if not name and exports:
                            mem.seek(lo + exports + 12)
                            mem.seek(lo + struct.unpack("<I", mem.read(4))[0])
                            name = mem.read(64).split(b"\0")[0].decode("latin1")
                        found.append((lo, lo + size, name or f"image-{size:x}"))
                        continue
            except (OSError, struct.error, ValueError, OverflowError):
                pass
            if path and "x" in f[1]:
                found.append((lo, hi, os.path.basename(path)))
    return sorted(found)


def record(a):
    if game():
        sys.exit("the game is running")
    out = f"{BASE}/waits/{time.strftime('%Y%m%d-%H%M%S')}"
    os.makedirs(out)
    env = {**os.environ, "LARP_WAITLOG": "Z:" + f"{out}/waits.txt".replace("/", "\\")}
    if a.ideas:
        env["LARP_TRY"] = a.ideas
    label = "chain"
    cmd = [f"{ROOT}/linux/bench.sh", "--no-card-times", "--script", a.script, "--save", a.save, "--set", f"upscaler_mode={a.mode}", label]
    began = time.time()
    bench = subprocess.Popen(cmd, env=env, stdout=open(f"{out}/bench.txt", "w"), stderr=subprocess.STDOUT)
    while bench.poll() is None:
        logs = [l for l in glob.glob(f"{BASE}/bench/runs/*-{label}/play.log") if os.path.getmtime(l) > began]
        if logs and b": measure" in open(max(logs), "rb").read():
            break
        time.sleep(0.5)
    else:
        sys.exit(open(f"{out}/bench.txt").read())
    time.sleep(5)
    pid = game()
    perf = subprocess.Popen(["perf", "record", "-k", "CLOCK_MONOTONIC_RAW", "--switch-events", "-e", "cycles:u", "-F", "2500", "-m", "1024",
                             "-p", pid, "-o", f"{out}/perf.data", "--", "sleep", "8"], stdout=subprocess.DEVNULL, stderr=open(f"{out}/perf.txt", "w"))
    time.sleep(1.5)
    open(f"{out}/waits.txt.go", "w").close()
    perf.wait()
    json.dump(modules(pid), open(f"{out}/modules.json", "w"))
    with open(f"{out}/names.txt", "w") as f:
        for t in os.listdir(f"/proc/{pid}/task"):
            try:
                f.write(f"{t} {open(f'/proc/{pid}/task/{t}/comm').read()}")
            except OSError:
                pass
    shutil.copy(EXE, f"{out}/MiniXS.exe")
    for end in (".pdb",):
        if os.path.exists(EXE[:-4] + end):
            shutil.copy(EXE[:-4] + end, f"{out}/MiniXS{end}")
    bench.wait()
    print(re.sub(r"(?s).*(Run \w+:)", r"\1", open(f"{out}/bench.txt").read())[:400])
    if not os.path.exists(f"{out}/waits.txt"):
        sys.exit("the waits were not written")
    return out


class Recording:
    def __init__(self, out):
        self.events, self.names, self.wakes, self.frames = {}, {}, collections.defaultdict(list), []
        self.spans = collections.defaultdict(list)
        thread = None
        for l in open(f"{out}/waits.txt"):
            f = l.split()
            if f[0] == "thread":
                thread = int(f[1])
                self.names[thread] = l.rstrip("\n").split(" ", 2)[2]
                self.events[thread] = []
                continue
            kind, what, a, b = f[0], int(f[1], 16), int(f[2]), int(f[3])
            if kind == "wake":
                self.wakes[what].append((a, thread))
            elif kind == "frame":
                self.frames.append((a, thread))
            elif kind in BLOCKS:
                self.events[thread].append((b, a, kind, what, tuple(int(x, 16) for x in f[4:])))
            else:
                self.spans[thread].append((a, b, kind))
        for v in [*self.events.values(), *self.wakes.values(), *self.spans.values(), self.frames]:
            v.sort()
        self.mods = [tuple(m) for m in json.load(open(f"{out}/modules.json"))]
        self.lows = [m[0] for m in self.mods]
        comm = dict(l.rstrip("\n").split(" ", 1) for l in open(f"{out}/names.txt"))
        by = {n[:15]: t for t, n in self.names.items()}
        self.tid = {by[n]: t for t, n in comm.items() if n in by}
        self.back = {t: w for w, t in self.tid.items()}
        self.samples, self.on = collections.defaultdict(list), collections.defaultdict(list)
        self.comm = comm
        text = subprocess.run(["perf", "script", "--ns", "--show-switch-events", "-F", "pid,tid,time,ip", "-i", f"{out}/perf.data"],
                              capture_output=True, text=True).stdout
        began = {}
        for l in text.splitlines():
            m = RE_SWITCH.match(l)
            if m:
                t = int(float(m[3]) * 1e7)
                if m[4] == "IN":
                    began[m[2]] = t
                elif m[2] in began:
                    self.on[m[2]].append((began.pop(m[2]), t))
                continue
            f = l.split()
            if len(f) >= 3 and f[1].endswith(":"):
                self.samples[f[0].split("/")[1]].append((int(float(f[1][:-1]) * 1e7), int(f[2], 16)))

    def module(self, x):
        i = bisect.bisect_right(self.lows, x) - 1
        return self.mods[i] if i >= 0 and x < self.mods[i][1] else None

    def ran(self, thread, a, b):
        """How long `thread` was on a processor in [a, b]."""
        runs = self.on.get(self.tid.get(thread), [])
        i = max(bisect.bisect_right(runs, (a,)) - 1, 0)
        total = 0
        while i < len(runs) and runs[i][0] < b:
            total += max(0, min(b, runs[i][1]) - max(a, runs[i][0]))
            i += 1
        return total


def walk(r, start, end, thread):
    """The chain from `end` on `thread` back to `start`: (from, to, thread,
    what), what None where it runs."""
    out, t = [], end
    while t > start and len(out) < 400000:
        events = r.events[thread]
        i = bisect.bisect_left(events, (t + 1,)) - 1
        while i >= 0 and events[i][0] - events[i][1] < 30:
            i -= 1
        if i < 0 or events[i][0] <= start:
            out.append((start, t, thread, None))
            break
        b, a, kind, what, callers = events[i]
        if b < t:
            out.append((b, t, thread, None))
        wakes = r.wakes.get(what, []) if kind != "sleep" else []
        j = bisect.bisect_right(wakes, (b, 1 << 40)) - 1
        while j >= 0 and wakes[j][1] == thread:
            j -= 1
        if kind not in ("sleep", "timeout") and j >= 0 and wakes[j][0] >= a - 100:
            at, by = wakes[j]
            at = min(at, b)
            out.append((max(at, start), b, thread, ("woken", what, callers)))
            t, thread = at, by
        else:
            out.append((max(a, start), b, thread, (kind, what, callers)))
            t = a
    return out


def read(out, a):
    r = Recording(out)
    lone = collections.Counter(t for _, t in r.frames).most_common(1)[0][0]
    marks = [t for t, w in r.frames if w == lone]
    n = len(marks) - 1
    print(f"{out}\n{n} frames of {(marks[-1] - marks[0]) / n / 1e4:.2f} ms; threads with waits {len(r.names)}, matched to the system's {len(r.tid)}")
    first = next(iter(r.samples.values()))[0][0] if r.samples else 0
    print(f"clocks: waits {marks[0] / 1e7:.3f}..{marks[-1] / 1e7:.3f} s, samples from {first / 1e7:.3f} s")
    by, what, running = collections.Counter(), collections.Counter(), []
    visits = collections.Counter()
    chain = walk(r, marks[0], marks[-1], lone)
    if a.steps:
        for x, y, thread, w in chain[:a.steps]:
            print(f"  {(x - marks[-1]) / 1e4:8.2f} {(y - x) / 1e4:6.3f} ms {r.names[thread]:<12} {'runs' if w is None else f'{w[0]} {w[1]:x}'}")
    for x, y, thread, w in chain:
        by[thread, "runs" if w is None else w[0]] += y - x
        if w is None:
            running.append((x, y, thread))
            visits[thread] += 1
        else:
            who = [f"{m[2][:18]}+{c - m[0]:x}" for c in w[2] if (m := r.module(c)) and m[2].lower() not in ("ntdll.dll", "kernelbase.dll")][:5]
            what[thread, w[0], f"{w[1]:x}", " < ".join(who)] += y - x
    ms = lambda v: v / n / 1e4
    going, ran = sum(y - x for x, y, _ in running), sum(r.ran(t, x, y) for x, y, t in running)
    woken = sum(v for (_, k), v in by.items() if k == "woken")
    print(f"\nthe chain, ms a frame: on a processor {ms(ran):.2f}, off it in the middle of work {ms(going - ran):.2f}, waking up {ms(woken):.2f}")
    threads = collections.Counter()
    for (t, k), v in by.items():
        threads[t] += v
    for t, v in threads.most_common(14):
        ran = sum(r.ran(t, x, y) for x, y, w in running if w == t)
        kinds = ", ".join(f"{k} {ms(x):.2f}" for (u, k), x in by.most_common() if u == t)
        print(f"  {ms(v):6.2f}  {r.names[t]:<14} {kinds}; on a processor {ms(ran):.2f}; {visits[t] / n:.1f} stretches")
    print("\nwaits in the chain, ms a frame")
    for (t, k, o, who), v in what.most_common(16):
        print(f"  {ms(v):6.2f}  {r.names[t]:<14} {k:<11} {o}  {who}")
    mods, per, spots = collections.Counter(), collections.defaultdict(collections.Counter), collections.Counter()
    for x, y, t in running:
        s = r.samples.get(r.tid.get(t), [])
        for i in range(bisect.bisect_left(s, (x,)), bisect.bisect_left(s, (y,))):
            m = r.module(s[i][1])
            name = m[2] if m else "unmapped"
            mods[name] += 1
            per[t][name] += 1
            if m:
                spots[name, s[i][1] - m[0]] += 1
    total = sum(mods.values()) or 1
    print(f"\nwhose code runs in the chain ({total} samples)")
    print("  all:", ", ".join(f"{k} {100 * v / total:.0f}%" for k, v in mods.most_common(8)))
    for t, v in sorted(per.items(), key=lambda e: -sum(e[1].values()))[:8]:
        s = sum(v.values())
        print(f"  {r.names[t]}: {100 * s / total:.0f}% of it;", ", ".join(f"{k} {100 * x / s:.0f}%" for k, x in v.most_common(5)))
    json.dump({"spots": [(m, o, c) for (m, o), c in spots.items()], "total": total}, open(f"{out}/spots.json", "w"))


p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
p.add_argument("--read", metavar="FOLDER")
p.add_argument("--steps", type=int, default=0, help="print this many steps of the chain")
p.add_argument("--ideas", default="", help="LARP_TRY for the run")
p.add_argument("--save", default="home")
p.add_argument("--script", default=f"{ROOT}/linux/bench/try.txt")
p.add_argument("--mode", default="ultra performance")
a = p.parse_args()
read(a.read or record(a), a)
