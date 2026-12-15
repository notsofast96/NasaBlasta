#!/usr/bin/env python3
"""Parse MiniXS play.log (+ sys-telemetry.jsonl), print bottleneck summary, and optionally record to research/perf-history.jsonl + research/PERF-LOG.md."""
import argparse
import datetime
import json
import os
import re
import statistics
import subprocess
from collections import defaultdict

REPO_ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
DEFAULT_HISTORY = os.path.join(REPO_ROOT, "research", "perf-history.jsonl")
DEFAULT_MD = os.path.join(REPO_ROOT, "research", "PERF-LOG.md")

RE_FRAME = re.compile(
    r"(?P<fps>[0-9.]+) fps, (?P<ms>[0-9.]+) ms/frame "
    r"\((?P<prep>[0-9.]+) ms preparing: copies (?P<copy_ms>[0-9.]+) ms (?P<copy_mb>[0-9.]+) MB; "
    r"(?P<gpu_wait>[0-9.]+) ms on the GPU; (?P<readback_ms>[0-9.]+) ms copying back (?P<readback_mb>[0-9.]+) MB\), "
    r"(?P<draws>\d+) draws/frame"
)
RE_PRESENT = re.compile(
    r"times between presents over (?P<n>\d+) frames: shortest (?P<min>[0-9.]+) ms, "
    r"median (?P<med>[0-9.]+), 95th percentile (?P<p95>[0-9.]+), 99th (?P<p99>[0-9.]+), longest (?P<max>[0-9.]+)"
)
RE_CARD = re.compile(
    r"graphics queue (?P<gfx>[0-9.]+) ms in \d+ kinds, compute queue (?P<cmp>[0-9.]+) ms in \d+ kinds.*"
    r"longest stretch in ms\): (?P<heaviest>.*?); the draws of all pipelines.*?as ms a frame: (?P<draws>.*)$"
)
RE_ITEM = re.compile(r"^(?P<name>.+?) (?P<ms>[0-9.]+) \((?P<n>[0-9.]+), (?P<longest>[0-9.]+)\)$")
RE_EXEC = re.compile(r"ExecuteCommandLists (?P<exec_ms>[0-9.]+) \((?P<exec_n>[0-9.]+), (?P<exec_max>[0-9.]+)\)")


RE_TIME = re.compile(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{6})")
RE_SCRIPT = re.compile(r"input script: .*: (measure|quit)\s*$")


def git_sha() -> str:
    try:
        return subprocess.check_output(
            ["git", "-C", REPO_ROOT, "rev-parse", "--short=7", "HEAD"],
            text=True,
            stderr=subprocess.DEVNULL,
        ).strip()
    except Exception:
        return "unknown"


def render_markdown(history_path: str, md_path: str) -> None:
    if not os.path.exists(history_path):
        return
    rows = [json.loads(line) for line in open(history_path) if line.strip()]
    out = [
        "# Performance Tracking Log (`PERF-LOG.md`)",
        "",
        "> Auto-generated from [`research/perf-history.jsonl`](perf-history.jsonl) by `linux/analyze-profile.py`.",
        "> Record a new run with: `./linux/analyze-profile.py --record <label> --ticket <tic-id> --notes \"...\"`",
        "",
        "## Scoreboard (In-World Gameplay Windows)",
        "",
        "| # | Date (UTC) | Ticket | Label | Profile | GPU | Res / Upscaler | Med FPS | Δ FPS | Med ms | 1% Low | Draws | CPU Prep | GPU Gfx | Copy Wait | Unsent Wait | GPU Busy% | Notes |",
        "|---:|---|---|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|",
    ]
    prev_fps = None
    for idx, r in enumerate(rows, 1):
        fps = r.get("fps_median")
        delta_str = "—"
        if fps is not None and prev_fps is not None and prev_fps > 0:
            pct = 100.0 * (fps - prev_fps) / prev_fps
            delta_str = f"{fps - prev_fps:+.1f} ({pct:+.1f}%)"
        if fps is not None:
            prev_fps = fps

        fmt = lambda v, s=".1f", suf="": f"{v:{s}}{suf}" if v is not None else "—"
        tic = r.get("ticket") or "—"
        out.append(
            f"| {idx} | {r.get('timestamp_utc', '—')[:16]} | `{tic}` | **{r.get('label', 'run')}** "
            f"| `{r.get('build_profile', '—')}` | `{r.get('gpu', '—')}` | {r.get('settings_summary', '—')} "
            f"| **{fmt(fps, '.1f')}** | {delta_str} | {fmt(r.get('frame_ms_median'), '.1f', ' ms')} "
            f"| {fmt(r.get('fps_1pct_low'), '.1f')} | {fmt(r.get('draws_median'), '.0f')} "
            f"| {fmt(r.get('cpu_prep_ms'), '.2f', ' ms')} | {fmt(r.get('gpu_gfx_ms'), '.2f', ' ms')} "
            f"| {fmt(r.get('bubble_copy_wait_ms'), '.2f', ' ms')} | {fmt(r.get('bubble_unsent_ms'), '.2f', ' ms')} "
            f"| {fmt(r.get('sysfs_gpu_busy_pct'), '.0f', '%')} | {r.get('notes', '')} |"
        )

    out.append("")
    out.append("## Run Details & Top Bottlenecks")
    out.append("")
    for idx, r in enumerate(rows, 1):
        tic = r.get("ticket") or "none"
        out.append(f"### {idx}. `{r.get('label', 'run')}` (Ticket: `{tic}`, Commit: `{r.get('git_sha', '—')}`)")
        out.append(f"- **Timestamp (UTC):** {r.get('timestamp_utc', '—')} · **Windows:** {r.get('windows', 0)} × 5s")
        out.append(
            f"- **Frame:** `{r.get('fps_median')} fps` median (`{r.get('frame_ms_median')} ms`), "
            f"p95 `{r.get('present_p95_ms')} ms`, p99 `{r.get('present_p99_ms')} ms` (`1% low ≈ {r.get('fps_1pct_low')} fps`), "
            f"draws `{r.get('draws_median')}`"
        )
        out.append(
            f"- **CPU / Queue:** prep `{r.get('cpu_prep_ms')} ms`, ExecuteCommandLists `{r.get('exec_cmd_lists_ms')} ms`, "
            f"GPU gfx `{r.get('gpu_gfx_ms')} ms`, GPU compute `{r.get('gpu_compute_ms')} ms`, "
            f"between-lists `{r.get('bubble_between_lists_ms')} ms` (copy-wait `{r.get('bubble_copy_wait_ms')} ms`, unsent `{r.get('bubble_unsent_ms')} ms`)"
        )
        if r.get("sysfs_gpu_busy_pct") is not None:
            out.append(
                f"- **Hardware (`{r.get('gpu')}`):** busy `{r.get('sysfs_gpu_busy_pct')}%`, "
                f"mem_busy `{r.get('sysfs_mem_busy_pct')}%`, max VRAM `{r.get('vram_max_mb')} MB`"
            )
        if r.get("notes"):
            out.append(f"- **Notes:** {r['notes']}")
        if r.get("top_passes"):
            out.append("- **Top GPU passes / bubbles:** " + ", ".join(f"`{name}` ({ms:.2f} ms)" for name, ms in r["top_passes"][:8]))
        out.append("")

    os.makedirs(os.path.dirname(md_path), exist_ok=True)
    with open(md_path, "w") as f:
        f.write("\n".join(out))


def log_time(line: str) -> "float | None":
    m = RE_TIME.match(line)
    return datetime.datetime.fromisoformat(m.group(1) + "+00:00").timestamp() if m else None


def measured_span(lines: list) -> "tuple[float, float] | None":
    """The span an input script marked: its `measure` step to its `quit`."""
    start = end = None
    for l in lines:
        m = RE_SCRIPT.search(l)
        if m and m.group(1) == "measure":
            start = log_time(l)
        elif m:
            end = log_time(l)
    if start is None:
        return None
    # A 5 s report covers the time before it: the first whole one ends 5 s in.
    return start + 5.0, end if end is not None and end > start else float("inf")


def trim(lines: list, span: "tuple[float, float]") -> list:
    """The lines inside `span`; those before the world (the settings) stay out of the samples."""
    kept, now = [], 0.0
    for l in lines:
        now = log_time(l) or now
        if span[0] <= now <= span[1] or not (RE_FRAME.search(l) or RE_PRESENT.search(l) or "LARP_CARD_TIMES" in l or "ExecuteCommandLists " in l):
            kept.append(l)
    return kept


def main():
    ap = argparse.ArgumentParser(description="Summarize MiniXS play.log & GPU telemetry")
    ap.add_argument("--log", default=os.path.expanduser("~/.local/share/minixs/play.log"))
    ap.add_argument("--sys", default=os.path.expanduser("~/.local/share/minixs/sys-telemetry.jsonl"))
    ap.add_argument("--min-draws", type=int, default=2000, help="Filter to in-world samples (>= draws/frame)")
    ap.add_argument("--top", type=int, default=15, help="Top GPU passes/shaders to print")
    ap.add_argument("--history", default=DEFAULT_HISTORY, help="Path to perf-history.jsonl")
    ap.add_argument("--md", default=DEFAULT_MD, help="Path to PERF-LOG.md")
    ap.add_argument("--render-md", action="store_true", help="Only regenerate PERF-LOG.md from perf-history.jsonl and exit")
    ap.add_argument("--record", metavar="LABEL", help="Append this run to perf-history.jsonl and update PERF-LOG.md")
    ap.add_argument("--ticket", help="Arbite ticket ID for --record (e.g. tic-a1b2)")
    ap.add_argument("--profile-name", default="release", help="Build profile label for --record (default: release)")
    ap.add_argument("--gpu-label", default="p1", help="GPU preset label for --record")
    ap.add_argument("--notes", default="", help="Short notes for --record")
    args = ap.parse_args()

    if args.render_md:
        render_markdown(args.history, args.md)
        print(f"Rendered {args.md} from {args.history}")
        return

    if not os.path.exists(args.log):
        raise SystemExit(f"Log not found: {args.log}")

    lines = open(args.log, errors="replace").read().splitlines()
    span = measured_span(lines)
    if span:
        lines = trim(lines, span)
        print("Only the input script's measured span is counted.\n")

    print("=== SESSION CONFIG ===")
    settings_summary = "3440x1440"
    for l in lines:
        if "settings.ini:" in l:
            m_res = re.search(r"resolution=([^,;]+)", l)
            m_up = re.search(r"upscaler_mode=([^,;]+)", l)
            m_fg = re.search(r"frame_generation=([^,;]+)", l)
            if m_res:
                settings_summary = f"{m_res.group(1).strip()} / {m_up.group(1).strip() if m_up else 'auto'} / FG:{m_fg.group(1).strip() if m_fg else 'off'}"
        if any(k in l for k in ["settings.ini:", "host card ", "D3D12 device made", "FSR: FidelityFX loader", "swap chain: presenting"]):
            print(" ", l.strip()[:160])

    frames = []
    presents = []
    card_gfx, card_cmp, exec_ms_list = [], [], []
    pass_totals = defaultdict(list)
    last_stage_totals = defaultdict(list)
    last_present = None
    in_world = False

    for l in lines:
        mp = RE_PRESENT.search(l)
        if mp:
            last_present = {k: float(v) for k, v in mp.groupdict().items()}
            continue
        mf = RE_FRAME.search(l)
        if mf:
            d = {k: float(v) for k, v in mf.groupdict().items()}
            in_world = d["draws"] >= args.min_draws
            if in_world:
                frames.append(d)
                if last_present:
                    presents.append(last_present)
            continue
        if in_world and "ExecuteCommandLists " in l:
            me = RE_EXEC.search(l)
            if me:
                exec_ms_list.append(float(me.group("exec_ms")))
        if in_world and "LARP_CARD_TIMES" in l:
            mc = RE_CARD.search(l)
            if mc:
                card_gfx.append(float(mc.group("gfx")))
                card_cmp.append(float(mc.group("cmp")))
                for item in mc.group("heaviest").split("; "):
                    mi = RE_ITEM.match(item.strip())
                    if mi:
                        pass_totals[mi.group("name")].append(float(mi.group("ms")))
                for item in mc.group("draws").split("; "):
                    parts = item.strip().rsplit(" ", 1)
                    if len(parts) == 2:
                        try:
                            last_stage_totals[parts[0]].append(float(parts[1]))
                        except ValueError:
                            pass

    med = lambda xs: round(statistics.median(xs), 3) if xs else None

    print(f"\n=== IN-WORLD SUMMARY (>= {args.min_draws} draws/frame: {len(frames)} 5s windows) ===")
    if not frames:
        print("  No in-world windows found (try lowering --min-draws).")
        return

    fps_med = med([f["fps"] for f in frames])
    ms_med = med([f["ms"] for f in frames])
    draws_med = med([f["draws"] for f in frames])
    prep_med = med([f["prep"] for f in frames])
    gpu_wait_med = med([f["gpu_wait"] for f in frames])
    p95_med = med([p["p95"] for p in presents]) if presents else None
    p99_med = med([p["p99"] for p in presents]) if presents else None
    low_1pct = round(1000.0 / max(0.1, p99_med), 2) if p99_med else None

    print(f"  FPS median:        {fps_med:6.2f} fps  (range {min(f['fps'] for f in frames):.1f}–{max(f['fps'] for f in frames):.1f})")
    print(f"  Frame time median: {ms_med:6.2f} ms   (draws/frame median: {draws_med:.0f})")
    if presents:
        print(f"  Present p95 / p99: {p95_med:6.2f} ms / {p99_med:6.2f} ms  (1% low ≈ {low_1pct:.1f} fps)")
    print(f"  CPU prep median:   {prep_med:6.2f} ms   (max {max(f['prep'] for f in frames):.2f} ms; copies {med([f['copy_ms'] for f in frames]):.2f} ms / {med([f['copy_mb'] for f in frames]):.2f} MB)")
    print(f"  CPU wait-for-GPU:  {gpu_wait_med:6.2f} ms   (readback {med([f['readback_ms'] for f in frames]):.2f} ms / {med([f['readback_mb'] for f in frames]):.2f} MB)")
    if exec_ms_list:
        print(f"  ExecuteCmdLists:   {med(exec_ms_list):6.2f} ms/frame")

    ranked = []
    if card_gfx:
        print(f"\n=== GPU HARDWARE TIMESTAMPS (LARP_CARD_TIMES=1, {len(card_gfx)} windows) ===")
        print(f"  Graphics queue busy: {med(card_gfx):6.2f} ms/frame")
        print(f"  Compute  queue busy: {med(card_cmp):6.2f} ms/frame")
        ranked = sorted(((statistics.median(v), k) for k, v in pass_totals.items()), reverse=True)
        print(f"\n  Top {args.top} GPU passes / bubbles (median ms/frame):")
        for ms, name in ranked[:args.top]:
            print(f"    {ms:7.3f} ms  {name}")
        ranked_ps = sorted(((statistics.median(v), k) for k, v in last_stage_totals.items()), reverse=True)
        print(f"\n  Top {min(10, args.top)} pixel/last-stage shaders (median ms/frame):")
        for ms, name in ranked_ps[:min(10, args.top)]:
            print(f"    {ms:7.3f} ms  {name}")
    else:
        print("\n=== GPU HARDWARE TIMESTAMPS ===")
        print("  Not present in this log — launch with `./linux/dev-run.sh --profile-gpu` to record LARP_CARD_TIMES=1.")

    sys_busy_med, sys_mem_med, sys_vram_max = None, None, None
    if os.path.exists(args.sys) and os.path.getsize(args.sys) > 0:
        rows = [json.loads(l) for l in open(args.sys) if l.strip()]
        if span:
            rows = [r for r in rows if span[0] <= r["t"] <= span[1]]
        print(f"\n=== LINUX SYSFS GPU UTILIZATION ({len(rows)} samples @ 2Hz) ===")
        best_vram = -1
        for pci in sorted({g for r in rows for g in r["gpus"]}):
            busy = [r["gpus"][pci]["busy"] for r in rows if pci in r["gpus"] and r["gpus"][pci]["busy"] is not None]
            mbusy = [r["gpus"][pci]["mem_busy"] for r in rows if pci in r["gpus"] and r["gpus"][pci]["mem_busy"] is not None]
            vram = [r["gpus"][pci]["vram_mb"] for r in rows if pci in r["gpus"] and r["gpus"][pci]["vram_mb"] is not None]
            if busy and (max(busy) > 0 or (vram and max(vram) > 500)):
                print(f"  {pci}: busy med={statistics.median(busy):5.1f}% max={max(busy):3d}% | mem_busy med={statistics.median(mbusy):5.1f}% | vram max={max(vram)} MB")
                if vram and max(vram) > best_vram:
                    best_vram = max(vram)
                    sys_busy_med = round(statistics.median(busy), 1)
                    sys_mem_med = round(statistics.median(mbusy), 1)
                    sys_vram_max = max(vram)

    if args.record:
        prev = None
        if os.path.exists(args.history):
            existing = [json.loads(l) for l in open(args.history) if l.strip()]
            if existing:
                prev = existing[-1]

        entry = {
            "timestamp_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "git_sha": git_sha(),
            "ticket": args.ticket,
            "label": args.record,
            "build_profile": args.profile_name,
            "gpu": args.gpu_label,
            "settings_summary": settings_summary,
            "windows": len(frames),
            "fps_median": round(fps_med, 2),
            "frame_ms_median": round(ms_med, 2),
            "present_p95_ms": round(p95_med, 2) if p95_med is not None else None,
            "present_p99_ms": round(p99_med, 2) if p99_med is not None else None,
            "fps_1pct_low": low_1pct,
            "draws_median": round(draws_med),
            "cpu_prep_ms": round(prep_med, 2),
            "cpu_gpu_wait_ms": round(gpu_wait_med, 2),
            "exec_cmd_lists_ms": round(med(exec_ms_list), 2) if exec_ms_list else None,
            "gpu_gfx_ms": round(med(card_gfx), 2) if card_gfx else None,
            "gpu_compute_ms": round(med(card_cmp), 2) if card_cmp else None,
            "bubble_between_lists_ms": med(pass_totals.get("between lists", [])),
            "bubble_copy_wait_ms": med(pass_totals.get("between lists: a submission sent and not begun, behind a wait for the copy queue", [])),
            "bubble_unsent_ms": med(pass_totals.get("between lists: a submission not yet sent", [])),
            "sysfs_gpu_busy_pct": sys_busy_med,
            "sysfs_mem_busy_pct": sys_mem_med,
            "vram_max_mb": sys_vram_max,
            "top_passes": [(name, round(ms, 3)) for ms, name in ranked[:10]],
            "notes": args.notes,
        }
        os.makedirs(os.path.dirname(args.history), exist_ok=True)
        with open(args.history, "a") as f:
            f.write(json.dumps(entry) + "\n")
        render_markdown(args.history, args.md)
        print(f"\n=== RECORDED RUN '{args.record}' -> {args.history} & {args.md} ===")
        if prev and prev.get("fps_median"):
            dfps = entry["fps_median"] - prev["fps_median"]
            dpct = 100.0 * dfps / prev["fps_median"]
            dms = entry["frame_ms_median"] - prev["frame_ms_median"]
            print(f"  Delta vs '{prev.get('label')}': {dfps:+.2f} fps ({dpct:+.1f}%), {dms:+.2f} ms/frame")


if __name__ == "__main__":
    main()
