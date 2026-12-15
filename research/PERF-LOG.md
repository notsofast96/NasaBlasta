# Performance Tracking Log (`PERF-LOG.md`)

> Auto-generated from [`research/perf-history.jsonl`](perf-history.jsonl) by `linux/analyze-profile.py`.
> Record a new run with: `./linux/analyze-profile.py --record <label> --ticket <tic-id> --notes "..."`

## Scoreboard (In-World Gameplay Windows)

| # | Date (UTC) | Ticket | Label | Profile | GPU | Res / Upscaler | Med FPS | Δ FPS | Med ms | 1% Low | Draws | CPU Prep | GPU Gfx | Copy Wait | Unsent Wait | GPU Busy% | Notes |
|---:|---|---|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 1 | 2026-12-12T20:28 | `—` | **baseline-dev-fast** | `dev-fast` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **19.2** | — | 52.1 ms | 15.6 | 10448 | 7.40 ms | — | — | — | — | Initial smoke test in Home area (lto=off, RADV transfer_queue off) |
| 2 | 2026-12-12T20:38 | `—` | **baseline-release** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **21.3** | +2.1 (+10.9%) | 47.0 ms | 14.7 | 7353 | 5.20 ms | 24.13 ms | 15.34 ms | 0.65 ms | 33% | ThinLTO baseline with LARP_CARD_TIMES=1; exposed 15.3 ms copy_queue wait stall |
| 3 | 2026-12-12T20:49 | `—` | **radv-transfer-queue** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **27.5** | +6.2 (+29.1%) | 36.4 ms | 23.1 | 6608 | 5.00 ms | 20.56 ms | 3.70 ms | 4.22 ms | 84% | LARP_RADV_TRANSFER_QUEUE=1 enabled by default (+29.1% median FPS, +57.1% 1% low) |
| 4 | 2026-12-12T21:20 | `tic-f777` | **tic-f777-inline-512kb** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **20.9** | -6.6 (-24.0%) | 48.0 ms | 15.2 | 10785 | 9.25 ms | 27.66 ms | 5.15 ms | 6.95 ms | 79% | LARP_INLINE_SMALL_COPIES=512KiB in heavy Home spot (10.8k draws); heapfeed sends ~16k copies/frame >512KiB so 6.9/8.8 sends spilled back to copy_queue (5.15ms copy wait) |
| 5 | 2026-12-12T21:25 | `tic-f777` | **tic-f777-inline-16mb** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **19.0** | -1.9 (-9.1%) | 52.6 ms | 15.8 | 12184 | 9.40 ms | 31.55 ms | 2.64 ms | 7.83 ms | 83% | LARP_INLINE_SMALL_COPIES=16384KiB in heavy Home spot (12.2k draws): copy waits cut 6.9->1.0/frame (5.15->2.64ms) & p99 improved (65.85->63.10ms), but 16k heapfeed copies moved off parallel SDMA onto GRAPHICS (+3.27ms gfx). Proves ReBAR GPU_UPLOAD direct heapfeed (LARP_HEAP_DIRECT) is the real win. |
| 6 | 2026-12-12T21:48 | `tic-7f0c` | **sendprep-off** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **20.6** | +1.6 (+8.2%) | 48.6 ms | 17.1 | 11877 | 7.90 ms | 29.29 ms | 5.81 ms | 8.26 ms | 86% | Home, OFF |
| 7 | 2026-12-12T21:51 | `tic-7f0c` | **sendprep-off** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **21.4** | +0.8 (+4.1%) | 46.7 ms | 18.7 | 12362 | 5.40 ms | 27.81 ms | 5.97 ms | 6.74 ms | 86% | Home, OFF |
| 8 | 2026-12-12T21:57 | `tic-7f0c` | **sendprep-off-marker** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **21.6** | +0.2 (+0.9%) | 46.4 ms | 19.1 | 12344 | 5.30 ms | 27.84 ms | 5.96 ms | 6.27 ms | 89% | Window marker (Home, view to neighborhood), steady 35 s only. LARP_SEND_AS_PREPARED=0 |
| 9 | 2026-12-12T21:57 | `tic-7f0c` | **sendprep-on-marker** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **21.8** | +0.2 (+0.9%) | 45.8 ms | 19.5 | 12171 | 5.40 ms | 27.42 ms | 5.39 ms | 7.07 ms | 88% | Same marker. LARP_SEND_AS_PREPARED=1, default min weight 256: one submission split per frame for the first ~20 s, then none (under the threshold). No gain |
| 10 | 2026-12-12T21:57 | `tic-7f0c` | **sendprep-on-w16-marker** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **21.4** | -0.4 (-1.8%) | 46.7 ms | 19.3 | 12508 | 5.50 ms | 27.74 ms | 5.71 ms | 7.22 ms | 88% | Same marker. LARP_SEND_AS_PREPARED=1, MIN_WEIGHT=16: ~6.7 of 8 submissions split, ~12.6 groups sent early per frame. No gain |
| 11 | 2026-12-12T22:34 | `tic-7cac` | **bench-neighborhood-baseline** | `release` | `31:00.0 (headless)` | 3440x1440 / native / FG:off | **18.7** | -2.7 (-12.6%) | 53.4 ms | 17.1 | 13372 | 6.30 ms | 30.69 ms | 5.79 ms | 10.04 ms | 86% | linux/bench.sh, middle of 3 runs (18.70/18.70/18.75 fps); frozen Home save, balcony turned 180 degrees |
| 12 | 2026-12-13T02:02 | `tic-1f25` | **thin-lists** | `release` | `p1` | 3440x1440 / native / FG:off | **23.6** | +4.9 (+26.2%) | 42.4 ms | 20.4 | 13295 | 6.25 ms | 29.09 ms | 6.43 ms | — | 22% | LARP_DEFER_LISTS=1, 8 translating threads, p1 at its 210 W cap |

## Run Details & Top Bottlenecks

### 1. `baseline-dev-fast` (Ticket: `none`, Commit: `8a58d63`)
- **Timestamp (UTC):** 2026-12-12T20:28:00Z · **Windows:** 42 × 5s
- **Frame:** `19.2 fps` median (`52.1 ms`), p95 `61.55 ms`, p99 `64.15 ms` (`1% low ≈ 15.59 fps`), draws `10448`
- **CPU / Queue:** prep `7.4 ms`, ExecuteCommandLists `None ms`, GPU gfx `None ms`, GPU compute `None ms`, between-lists `None ms` (copy-wait `None ms`, unsent `None ms`)
- **Notes:** Initial smoke test in Home area (lto=off, RADV transfer_queue off)

### 2. `baseline-release` (Ticket: `none`, Commit: `8a58d63`)
- **Timestamp (UTC):** 2026-12-12T20:38:00Z · **Windows:** 19 × 5s
- **Frame:** `21.3 fps` median (`47.0 ms`), p95 `57.0 ms`, p99 `68.2 ms` (`1% low ≈ 14.66 fps`), draws `7353`
- **CPU / Queue:** prep `5.2 ms`, ExecuteCommandLists `16.44 ms`, GPU gfx `24.13 ms`, GPU compute `0.0 ms`, between-lists `20.585 ms` (copy-wait `15.336 ms`, unsent `0.652 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `33.0%`, mem_busy `5.0%`, max VRAM `11721 MB`
- **Notes:** ThinLTO baseline with LARP_CARD_TIMES=1; exposed 15.3 ms copy_queue wait stall
- **Top GPU passes / bubbles:** `between lists` (20.59 ms), `between lists: a submission sent and not begun` (16.09 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (15.34 ms), `between lists: lists of one submission` (3.44 ms), `layer: FSR upscaling` (1.03 ms)

### 3. `radv-transfer-queue` (Ticket: `none`, Commit: `8a58d63`)
- **Timestamp (UTC):** 2026-12-12T20:49:00Z · **Windows:** 66 × 5s
- **Frame:** `27.5 fps` median (`36.35 ms`), p95 `40.55 ms`, p99 `43.25 ms` (`1% low ≈ 23.12 fps`), draws `6608`
- **CPU / Queue:** prep `5.0 ms`, ExecuteCommandLists `None ms`, GPU gfx `20.56 ms`, GPU compute `0.0 ms`, between-lists `12.242 ms` (copy-wait `3.704 ms`, unsent `4.222 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `84.0%`, mem_busy `8.0%`, max VRAM `13480 MB`
- **Notes:** LARP_RADV_TRANSFER_QUEUE=1 enabled by default (+29.1% median FPS, +57.1% 1% low)
- **Top GPU passes / bubbles:** `between lists` (12.24 ms), `between lists: a submission sent and not begun` (4.23 ms), `between lists: a submission not yet sent` (4.22 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (3.70 ms), `between lists: lists of one submission` (3.50 ms), `layer: ray-tracing structure builds` (0.94 ms), `layer: FSR upscaling` (0.91 ms)

### 4. `tic-f777-inline-512kb` (Ticket: `tic-f777`, Commit: `160dadb`)
- **Timestamp (UTC):** 2026-12-12T21:20:07Z · **Windows:** 12 × 5s
- **Frame:** `20.9 fps` median (`48.0 ms`), p95 `57.5 ms`, p99 `65.85 ms` (`1% low ≈ 15.19 fps`), draws `10785`
- **CPU / Queue:** prep `9.25 ms`, ExecuteCommandLists `10.21 ms`, GPU gfx `27.66 ms`, GPU compute `0.0 ms`, between-lists `15.816 ms` (copy-wait `5.152 ms`, unsent `6.954 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `79%`, mem_busy `10%`, max VRAM `12371 MB`
- **Notes:** LARP_INLINE_SMALL_COPIES=512KiB in heavy Home spot (10.8k draws); heapfeed sends ~16k copies/frame >512KiB so 6.9/8.8 sends spilled back to copy_queue (5.15ms copy wait)
- **Top GPU passes / bubbles:** `between lists` (15.82 ms), `between lists: a submission not yet sent` (6.95 ms), `between lists: a submission sent and not begun` (5.94 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.15 ms), `between lists: lists of one submission` (4.39 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (3.86 ms), `between lists: a list the queue had and not begun, after layer: mip handles' copies` (2.61 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (1.43 ms)

### 5. `tic-f777-inline-16mb` (Ticket: `tic-f777`, Commit: `160dadb`)
- **Timestamp (UTC):** 2026-12-12T21:25:03Z · **Windows:** 13 × 5s
- **Frame:** `19.0 fps` median (`52.6 ms`), p95 `58.4 ms`, p99 `63.1 ms` (`1% low ≈ 15.85 fps`), draws `12184`
- **CPU / Queue:** prep `9.4 ms`, ExecuteCommandLists `10.8 ms`, GPU gfx `31.55 ms`, GPU compute `0.0 ms`, between-lists `17.339 ms` (copy-wait `2.637 ms`, unsent `7.833 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `83.0%`, mem_busy `12.0%`, max VRAM `11823 MB`
- **Notes:** LARP_INLINE_SMALL_COPIES=16384KiB in heavy Home spot (12.2k draws): copy waits cut 6.9->1.0/frame (5.15->2.64ms) & p99 improved (65.85->63.10ms), but 16k heapfeed copies moved off parallel SDMA onto GRAPHICS (+3.27ms gfx). Proves ReBAR GPU_UPLOAD direct heapfeed (LARP_HEAP_DIRECT) is the real win.
- **Top GPU passes / bubbles:** `between lists` (17.34 ms), `between lists: a submission not yet sent` (7.83 ms), `between lists: lists of one submission` (4.78 ms), `between lists: a submission sent and not begun` (4.38 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.17 ms), `layer: inline small buffer copies` (3.27 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (2.64 ms), `between lists: a submission sent and not begun, no wait put on the queue` (1.63 ms)

### 6. `sendprep-off` (Ticket: `tic-7f0c`, Commit: `0302455`)
- **Timestamp (UTC):** 2026-12-12T21:48:48Z · **Windows:** 62 × 5s
- **Frame:** `20.55 fps` median (`48.65 ms`), p95 `55.5 ms`, p99 `58.3 ms` (`1% low ≈ 17.15 fps`), draws `11877`
- **CPU / Queue:** prep `7.9 ms`, ExecuteCommandLists `9.32 ms`, GPU gfx `29.29 ms`, GPU compute `0.0 ms`, between-lists `18.494 ms` (copy-wait `5.806 ms`, unsent `8.257 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `86%`, mem_busy `13%`, max VRAM `16279 MB`
- **Notes:** Home, OFF
- **Top GPU passes / bubbles:** `between lists` (18.49 ms), `between lists: a submission not yet sent` (8.26 ms), `between lists: a submission sent and not begun` (6.47 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.81 ms), `between lists: lists of one submission` (4.74 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.37 ms), `between lists: a list the queue had and not begun, after layer: mip handles' copies` (2.67 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (1.78 ms)

### 7. `sendprep-off` (Ticket: `tic-7f0c`, Commit: `0302455`)
- **Timestamp (UTC):** 2026-12-12T21:51:03Z · **Windows:** 13 × 5s
- **Frame:** `21.4 fps` median (`46.7 ms`), p95 `50.7 ms`, p99 `53.6 ms` (`1% low ≈ 18.66 fps`), draws `12362`
- **CPU / Queue:** prep `5.4 ms`, ExecuteCommandLists `7.36 ms`, GPU gfx `27.81 ms`, GPU compute `0.0 ms`, between-lists `18.36 ms` (copy-wait `5.972 ms`, unsent `6.743 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `86.0%`, mem_busy `13.0%`, max VRAM `12355 MB`
- **Notes:** Home, OFF
- **Top GPU passes / bubbles:** `between lists` (18.36 ms), `between lists: a submission not yet sent` (6.74 ms), `between lists: a submission sent and not begun` (6.28 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.97 ms), `between lists: lists of one submission` (5.36 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.77 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (2.95 ms), `between lists: a list the queue had and not begun, after layer: the present's copy` (2.27 ms)

### 8. `sendprep-off-marker` (Ticket: `tic-7f0c`, Commit: `0302455`)
- **Timestamp (UTC):** 2026-12-12T21:57:15Z · **Windows:** 7 × 5s
- **Frame:** `21.6 fps` median (`46.4 ms`), p95 `50.4 ms`, p99 `52.5 ms` (`1% low ≈ 19.05 fps`), draws `12344`
- **CPU / Queue:** prep `5.3 ms`, ExecuteCommandLists `7.31 ms`, GPU gfx `27.84 ms`, GPU compute `0.0 ms`, between-lists `17.958 ms` (copy-wait `5.955 ms`, unsent `6.267 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `89%`, mem_busy `15%`, max VRAM `12098 MB`
- **Notes:** Window marker (Home, view to neighborhood), steady 35 s only. LARP_SEND_AS_PREPARED=0
- **Top GPU passes / bubbles:** `between lists` (17.96 ms), `between lists: a submission sent and not begun` (6.28 ms), `between lists: a submission not yet sent` (6.27 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.96 ms), `between lists: lists of one submission` (5.39 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.88 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (2.98 ms), `between lists: a list the queue had and not begun, after list start, before a draw or dispatch` (1.55 ms)

### 9. `sendprep-on-marker` (Ticket: `tic-7f0c`, Commit: `0302455`)
- **Timestamp (UTC):** 2026-12-12T21:57:28Z · **Windows:** 7 × 5s
- **Frame:** `21.8 fps` median (`45.8 ms`), p95 `49.8 ms`, p99 `51.4 ms` (`1% low ≈ 19.46 fps`), draws `12171`
- **CPU / Queue:** prep `5.4 ms`, ExecuteCommandLists `7.46 ms`, GPU gfx `27.42 ms`, GPU compute `0.0 ms`, between-lists `17.858 ms` (copy-wait `5.392 ms`, unsent `7.066 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `88.5%`, mem_busy `15.0%`, max VRAM `12147 MB`
- **Notes:** Same marker. LARP_SEND_AS_PREPARED=1, default min weight 256: one submission split per frame for the first ~20 s, then none (under the threshold). No gain
- **Top GPU passes / bubbles:** `between lists` (17.86 ms), `between lists: a submission not yet sent` (7.07 ms), `between lists: a submission sent and not begun` (5.97 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.39 ms), `between lists: lists of one submission` (4.82 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.77 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (2.48 ms), `between lists: a list the queue had and not begun, after list start, before a draw or dispatch` (1.15 ms)

### 10. `sendprep-on-w16-marker` (Ticket: `tic-7f0c`, Commit: `0302455`)
- **Timestamp (UTC):** 2026-12-12T21:57:40Z · **Windows:** 7 × 5s
- **Frame:** `21.4 fps` median (`46.7 ms`), p95 `50.8 ms`, p99 `51.9 ms` (`1% low ≈ 19.27 fps`), draws `12508`
- **CPU / Queue:** prep `5.5 ms`, ExecuteCommandLists `7.94 ms`, GPU gfx `27.74 ms`, GPU compute `0.0 ms`, between-lists `18.648 ms` (copy-wait `5.706 ms`, unsent `7.219 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `88%`, mem_busy `14%`, max VRAM `12164 MB`
- **Notes:** Same marker. LARP_SEND_AS_PREPARED=1, MIN_WEIGHT=16: ~6.7 of 8 submissions split, ~12.6 groups sent early per frame. No gain
- **Top GPU passes / bubbles:** `between lists` (18.65 ms), `between lists: a submission not yet sent` (7.22 ms), `between lists: a submission sent and not begun` (6.48 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.71 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.92 ms), `between lists: lists of one submission` (4.86 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (2.41 ms), `between lists: a list the queue had and not begun, after list start, before a draw or dispatch` (1.29 ms)

### 11. `bench-neighborhood-baseline` (Ticket: `tic-7cac`, Commit: `65207e1`)
- **Timestamp (UTC):** 2026-12-12T22:34:16Z · **Windows:** 8 × 5s
- **Frame:** `18.7 fps` median (`53.4 ms`), p95 `57.0 ms`, p99 `58.55 ms` (`1% low ≈ 17.08 fps`), draws `13372`
- **CPU / Queue:** prep `6.3 ms`, ExecuteCommandLists `8.32 ms`, GPU gfx `30.69 ms`, GPU compute `0.0 ms`, between-lists `21.953 ms` (copy-wait `5.793 ms`, unsent `10.035 ms`)
- **Hardware (`31:00.0 (headless)`):** busy `86%`, mem_busy `12%`, max VRAM `12136 MB`
- **Notes:** linux/bench.sh, middle of 3 runs (18.70/18.70/18.75 fps); frozen Home save, balcony turned 180 degrees
- **Top GPU passes / bubbles:** `between lists` (21.95 ms), `between lists: a submission not yet sent` (10.04 ms), `between lists: a submission sent and not begun` (6.23 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (5.79 ms), `between lists: lists of one submission` (5.73 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (5.03 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (3.42 ms), `draws: vertex b3ba0ef9ee352720 + pixel 7115e46a79c78f98` (2.00 ms)

### 12. `thin-lists` (Ticket: `tic-1f25`, Commit: `6ec4e3b`)
- **Timestamp (UTC):** 2026-12-13T02:02:37Z · **Windows:** 8 × 5s
- **Frame:** `23.6 fps` median (`42.4 ms`), p95 `46.55 ms`, p99 `48.9 ms` (`1% low ≈ 20.45 fps`), draws `13295`
- **CPU / Queue:** prep `6.25 ms`, ExecuteCommandLists `13.45 ms`, GPU gfx `29.09 ms`, GPU compute `0.0 ms`, between-lists `12.654 ms` (copy-wait `6.427 ms`, unsent `None ms`)
- **Hardware (`p1`):** busy `22.0%`, mem_busy `1.0%`, max VRAM `30834 MB`
- **Notes:** LARP_DEFER_LISTS=1, 8 translating threads, p1 at its 210 W cap
- **Top GPU passes / bubbles:** `between lists` (12.65 ms), `between lists: a submission sent and not begun` (7.15 ms), `between lists: a submission sent and not begun, behind a wait for the copy queue` (6.43 ms), `between lists: lists of one submission` (5.46 ms), `between lists: the lists' read-backs of their timestamps, by one in 8 measured` (4.84 ms), `between lists: a list the queue had and not begun, after layer: uploads into texture objects` (4.63 ms), `draws: vertex b3ba0ef9ee352720 + pixel 7115e46a79c78f98` (1.87 ms), `draws: mesh c89489afd89ee7f0 + pixel 59b1ba494f18c894` (1.20 ms)
