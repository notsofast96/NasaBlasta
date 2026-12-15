#!/usr/bin/env python3
"""Draws what the game's threads do over a few frames, and counts who runs
when whom stops (tic-42f8). Needs the game running; no root.

  ./linux/threads.py                   # record 2 s now, draw 4 frames
  ./linux/threads.py --wait-for <label>  # when bench run <label> measures
  ./linux/threads.py --read <folder>   # draw an earlier recording again

Writes threads.html and threads.txt to ~/.local/share/minixs/threads/<time>/.
"""
import argparse, bisect, collections, glob, html, os, re, subprocess, sys, time

BASE = os.path.expanduser("~/.local/share/minixs")
RE_SWITCH = re.compile(r"^\s*(.+?)\s+(\d+)/(\d+)\s+(?:\[\d+\]\s+)?(\d+\.\d+):\s+PERF_RECORD_SWITCH(?:_CPU_WIDE)?\s+(IN|OUT)(\s+preempt)?")


def game():
    best = (0, None)
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            if b"MiniXS.exe" in open(f"/proc/{p}/cmdline", "rb").read():
                best = max(best, (len(os.listdir(f"/proc/{p}/task")), p))
        except OSError:
            pass
    return best[1]


def record(a):
    if a.wait_for:
        end = time.time() + 240
        while True:
            logs = sorted(glob.glob(f"{BASE}/bench/runs/*-{a.wait_for}/play.log"))
            if logs and b": measure" in open(logs[-1], "rb").read():
                break
            if time.time() > end:
                sys.exit("that run never came to its measurement")
            time.sleep(0.5)
        time.sleep(3)
    pid = game() or sys.exit("the game is not running")
    out = f"{BASE}/threads/{time.strftime('%Y%m%d-%H%M%S')}"
    os.makedirs(out)
    r = subprocess.run(["perf", "record", "--switch-events", "-e", "dummy:u", "-m", "512", "-p", pid, "-o", f"{out}/perf.data",
                        "--", "sleep", str(a.seconds)], capture_output=True, text=True)
    names = {}
    for t in os.listdir(f"/proc/{pid}/task"):
        try:
            names[t] = open(f"/proc/{pid}/task/{t}/comm").read().strip()
        except OSError:
            pass
    open(f"{out}/names.txt", "w").writelines(f"{t} {n}\n" for t, n in names.items())
    text = subprocess.run(["perf", "script", "--show-switch-events", "-F", "comm,pid,tid,time", "-i", f"{out}/perf.data"],
                          capture_output=True, text=True)
    open(f"{out}/switches.txt", "w").write(text.stdout)
    if "PERF_RECORD_SWITCH" not in text.stdout:
        sys.exit("no switches were recorded:\n" + r.stderr + text.stderr)
    return out


def load(out):
    names = dict(l.rstrip("\n").split(" ", 1) for l in open(f"{out}/names.txt"))
    began, runs, gone, preempted = {}, collections.defaultdict(list), [], 0
    first = last = None
    for l in open(f"{out}/switches.txt"):
        m = RE_SWITCH.match(l)
        if not m:
            continue
        tid, t = m[3], float(m[4])
        first = t if first is None else first
        last = t
        if m[5] == "IN":
            began[tid] = t
        else:
            a = began.pop(tid, first if tid not in runs else None)
            if a is not None and t > a:
                runs[tid].append((a, t, bool(m[6])))
    for tid, a in began.items():
        runs[tid].append((a, last, False))
    for r in runs.values():
        r.sort()
    return names, runs, first, last


def merged(runs, gap):
    out = []
    for a, b, _ in runs:
        if out and a - out[-1][1] < gap:
            out[-1][1] = b
        else:
            out.append([a, b])
    return out


def report(out, a):
    names, runs, first, last = load(out)
    span = last - first
    busy = {t: sum(b - x for x, b, _ in r) / span for t, r in runs.items()}
    lanes = sorted((t for t in runs if busy[t] >= a.least / 100), key=lambda t: -busy[t])[: a.lanes]
    label = {t: f"{names.get(t, '?')} {t}" for t in runs}
    said = [f"{span:.2f} s recorded, {len(runs)} threads seen, {sum(busy.values()):.1f} threads' worth of work; "
            f"{sum(len(r) for r in runs.values()) / span:,.0f} starts a second"]

    # How many run at once.
    events = sorted([(x, 1) for r in runs.values() for x, _, _ in r] + [(b, -1) for r in runs.values() for _, b, _ in r])
    at, since, held = 0, first, collections.Counter()
    quiet, began = [], None
    for t, d in events:
        held[at] += t - since
        at, since = at + d, t
        if at <= a.few and began is None:
            began = t
        elif at > a.few and began is not None:
            quiet.append((began, t))
            began = None
    quiet = [(x, y) for x, y in quiet if y - x >= 50e-6]
    said.append("threads running at once, share of the time: " + ", ".join(
        f"{lo}-{hi}: {100 * sum(held[i] for i in range(lo, hi + 1)) / span:.0f} %" for lo, hi in
        ((0, 1), (2, 4), (5, 8), (9, 12), (13, 16), (17, 20), (21, 24), (25, 99))))

    # Who runs while few do: the thin places of the chain.
    thin = collections.Counter()
    for x, y in quiet:
        for t, r in runs.items():
            i = max(bisect.bisect_left(r, (x,)) - 1, 0)
            while i < len(r) and r[i][0] < y:
                thin[t] += max(0, min(y, r[i][1]) - max(x, r[i][0]))
                i += 1
    total = sum(y - x for x, y in quiet)
    said.append(f"\nat most {a.few} threads run for {100 * total / span:.0f} % of the time, in {len(quiet) / span:.0f} stretches a second; "
                "running in them, as a share of them:")
    said += [f"  {100 * v / total:5.1f} %  {label[t]}" for t, v in thin.most_common(12)] if total else []

    # Pairs that take turns: together less, and one or the other more, than by chance.
    step = 20e-6
    import array
    n = int(span / step) + 1
    masks = {}
    for t in lanes:
        bits = bytearray(n)
        for x, b, _ in runs[t]:
            i, j = int((x - first) / step), int((b - first) / step)
            bits[i:j + 1] = b"\1" * (j + 1 - i)
        masks[t] = int.from_bytes(bits, "little")
    ones = {t: m.bit_count() / n for t, m in masks.items()}
    pairs = []
    for i, s in enumerate(lanes):
        for t in lanes[i + 1:]:
            both = (masks[s] & masks[t]).bit_count() / n
            chance = ones[s] * ones[t]
            if chance > 0.01:
                pairs.append((both / chance, s, t, both, ones[s] + ones[t] - both))
    pairs.sort()
    said.append("\npairs that overlap least, against two threads as busy that know nothing of each other (1.00):")
    said += [f"  {r:.2f}  {label[s]} and {label[t]}: both {100 * b:.0f} %, at least one {100 * o:.0f} %" for r, s, t, b, o in pairs[:15]]
    said.append("and most:")
    said += [f"  {r:.2f}  {label[s]} and {label[t]}: both {100 * b:.0f} %" for r, s, t, b, _ in pairs[-8:][::-1]]

    # Whose stop is followed at once by whose start, beyond chance.
    starts = sorted((x, t) for t in lanes for x, _, _ in runs[t])
    when = [s[0] for s in starts]
    rate = collections.Counter(t for _, t in starts)
    follow, stops = collections.Counter(), collections.Counter()
    near = 15e-6
    for s in lanes:
        for _, b, pre in runs[s]:
            if pre:
                continue
            stops[s] += 1
            for i in range(bisect.bisect_left(when, b - near), bisect.bisect_right(when, b + near)):
                if starts[i][1] != s:
                    follow[s, starts[i][1]] += 1
    lift = sorted(((c / (stops[s] * rate[t] / span * 2 * near), c / stops[s], c, s, t) for (s, t), c in follow.items() if c >= 20), reverse=True)
    said.append("\nwho starts within 15 us of whose stop, against chance (1.0):")
    said += [f"  {l:5.1f}x  {100 * share:3.0f} % of the stops of {label[s]} -> {label[t]} ({c})" for l, share, c, s, t in lift[:15]]
    open(f"{out}/threads.txt", "w").write("\n".join(said) + "\n")
    print("\n".join(said))

    # The picture: lanes over `a.ms`, from the middle.
    x0 = first + (span - a.ms / 1e3) / 2
    x1 = x0 + a.ms / 1e3
    width, left, high = 1800, 190, 15
    px = lambda t: left + (t - x0) / (x1 - x0) * width
    colours = {"title-main": "#4c9be8", "larp-list": "#e8a33d", "vkd3d": "#5fbf77"}
    order = sorted(lanes, key=lambda t: (not names.get(t, "").startswith("title"), names.get(t, "").startswith("larp-list"), int(t)))
    top, svg = 70, []
    edges = [x0] + sorted({min(max(t, x0), x1) for t, _ in events}) + [x1]
    counts, at = [], 0
    for t, d in events:
        at += d
        if x0 <= t <= x1:
            counts.append((t, at))
    path = f"M{left},{top - 8}" + "".join(f"H{px(t):.1f}V{top - 8 - n * 1.5:.1f}" for t, n in counts) + f"H{left + width}V{top - 8}Z"
    for q, r in quiet:
        if r > x0 and q < x1:
            svg.append(f'<rect x="{px(max(q, x0)):.1f}" y="{top - 8}" width="{max(px(min(r, x1)) - px(max(q, x0)), .6):.1f}" height="{len(order) * high + 12}" class="q"/>')
    svg.append(f'<path d="{path}" class="n"/><text x="4" y="{top - 14}">threads running</text>')
    for ms in range(0, int(a.ms) + 1, 5):
        x = px(x0 + ms / 1e3)
        svg.append(f'<path d="M{x:.1f},{top - 8}V{top + len(order) * high}" class="g"/><text x="{x + 2:.1f}" y="{top + len(order) * high + 12}">{ms} ms</text>')
    for k, t in enumerate(order):
        y = top + k * high
        colour = next((c for n, c in colours.items() if names.get(t, "").startswith(n)), "#b58ae0")
        svg.append(f'<text x="4" y="{y + 11}">{html.escape(label[t])} {100 * busy[t]:.0f}%</text>')
        d = "".join(f"M{px(max(p, x0)):.2f},{y + 2}H{max(px(min(q, x1)), px(max(p, x0)) + .4):.2f}v{high - 4}H{px(max(p, x0)):.2f}z"
                    for p, q in merged(runs[t], 1e-6) if q > x0 and p < x1)
        svg.append(f'<path d="{d}" fill="{colour}"/>')
    tall = top + len(order) * high + 20
    page = f"""<!doctype html><meta charset=utf-8><title>The game's threads over {a.ms:g} ms</title>
<style>body{{background:#15171c;color:#cfd3da;font:13px sans-serif;margin:16px}}svg text{{fill:#aab0bb;font:10px monospace}}
.g{{stroke:#333842;stroke-width:1}}.n{{fill:#6b7280}}.q{{fill:#d9485f;opacity:.28}}pre{{color:#aab0bb}}div{{overflow:auto}}</style>
<h2>The game's threads over {a.ms:g} ms</h2>
<p>A bar is a thread at work, a gap is it waiting. Blue: the game's. Orange: MiniXS's list translators. Purple: other. Green: vkd3d.
Red bands: at most {a.few} threads run. Zoom with the browser.</p>
<div><svg width="{left + width + 10}" height="{tall}" viewBox="0 0 {left + width + 10} {tall}">{''.join(svg)}</svg></div>
<pre>{html.escape(chr(10).join(said))}</pre>"""
    open(f"{out}/threads.html", "w").write(page)
    print(f"\n{out}/threads.html")


p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
p.add_argument("--seconds", type=float, default=2)
p.add_argument("--ms", type=float, default=100, help="milliseconds drawn (default 100)")
p.add_argument("--lanes", type=int, default=44)
p.add_argument("--least", type=float, default=2, help="leave out threads busy less than this %% (default 2)")
p.add_argument("--few", type=int, default=4, help="mark where at most this many threads run (default 4)")
p.add_argument("--wait-for", metavar="LABEL")
p.add_argument("--read", metavar="FOLDER")
a = p.parse_args()
report(a.read or record(a), a)
