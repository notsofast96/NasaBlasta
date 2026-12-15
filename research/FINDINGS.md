# Research Findings — Bespoke Linux/RDNA 4 & Multi-GPU Xbox Series Runner

> Living engineering log for tuning and extending this `MiniXS` fork on Fedora Linux with a many-core AMD Zen 2 workstation and several RDNA 4 (Navi 48) cards.

---

## 1. Codebase Lineage & Sibling Projects on This Machine

All four Xbox Series translation layers compared here descend from the same Rust `larp` architecture (`crates/larp-*`, GPL-3.0-or-later):

| Repo / Binary | Path | Focus & Strengths |
|---|---|---|
| **MiniXS** *(our base)* | sibling checkout (`MiniXS`) | Windows-targeted fork (`v2.1.x`). Best RDNA 2/3/4 stability (`device_removed` workarounds, extra DXIL passes `uniformity.rs`/`reuse.rs`/`opt/guarded_facts.rs`/`lower/int_image.rs`), on-demand async pipeline caching (`drivercache.rs`, `LARP_COMPILE_ASYNC`), runtime crash guards (`crashguard.rs`, `LARP_CHILD_GUARD`), embedded replacement shaders (86 DXIL blobs), explicit multi-adapter selection (`adapter.rs`, `hostcaps.rs`). |
| **LarpCity (`larp`)** | sibling checkout (`larp`) | Official Linux/Proton harness (`linux/build.sh`, `run.sh`, `setup.sh`, `common.sh`), AMD VRAM residency & copy heaps (`residency.rs`, `copyheaps.rs`, `host/copy_stream.rs`, `LARP_INLINE_SMALL_COPIES`, `LARP_UMA_SINGLE_COPY`), CPU FFT convolution reverb, AMD Anti-Lag 2. |
| **VODKA (`v0.6.3`)** | sibling checkout (`vodka`) | NVIDIA/Windows-only tested fork with huge **vendor-agnostic** CPU/GPU/streaming optimizations (+20–30% FPS, −38% CPU prep). Only calls itself NVIDIA-only due to Windows `amdxc64.dll` compiler issues (irrelevant on Linux Mesa RADV/ACO). |
| **VIctory-xmem** | sibling checkout (`victory-xmem`) | Linux AMD RADV specialist fork. Patches Mesa RADV (`patches/mesa.patch`) for zero-copy unified memory over ReBAR and documents RDNA 2/3/4 cross-queue/SDMA behavior in `docs/ARCHITECTURE-PERF.md`. |

### Why `MiniXS` Was Chosen as Our Base
- Most stable baseline on Fedora + RADV + RDNA 4 (`GFX1201`).
- On-demand per-pipeline caching eliminates 30-minute cold pre-warms during dev iteration.
- Already has `adapter.rs` (`LARP_ADAPTER`) and manual swapchain-free FSR 4 frame generation (`fsrfg.rs` + `dlssfg.rs`), which gives a clean seam for 2-GPU offloading.
- We ported `larp`'s `linux/` harness into `linux/`, added `[profile.dev-fast]` (1.3s incremental rebuilds), and added `linux/dev-run.sh` + `linux/analyze-profile.py`.

---

## 2. Workstation Hardware & Why Our CPU/GPU Layout Matters

- **CPU:** Zen 2, many cores.
  - Exact same CPU microarchitecture as Xbox Series X|S. All console x86-64 instructions (`clzero`, `rdpru`, `rdpid`, `monitorx`/`mwaitx`, `clwb`, `extrq`, `insertq` in `larp-loader/src/console_insn.rs`) execute natively in silicon with **zero `#UD` emulation faults**.
- **GPUs:** several identical RDNA 4 cards (`Navi 48`, `GFX1201`, 32 GB each). In this log, `p1` and `p2` are the two headless cards used for game work and `monitor` is the card driving the displays; scripts find them by serial (`MINIXS_GPU_SERIALS` in `linux.env`).

- **32 GB VRAM advantage:** Xbox Series X has 16 GB *total* unified RAM. Each R9700 has 32 GB VRAM alone, meaning:
  - No VRAM pressure/eviction stalls (`~11.7–12.8 GB` used in world at native `3440×1440`).
  - For 2-GPU experiments, mirroring scene/RT data across two 32 GB cards fits effortlessly if ever needed.

---

## 3. Baseline Profiling Results (2026-12-12)

### Test Scene
- **Location:** Home area (heaviest draw-call area in user's save, ~7,350–12,600 draws/frame)
- **Settings:** `3440×1440`, `upscaler_mode=native`, `frame_generation=off`, Hardware RT ON, `GE-Proton11-17`, RADV `GFX1201`
- **GPU:** Headless `31:00.0` (`--gpus headless`), ThinLTO `--release`, `--profile-gpu` (`LARP_CARD_TIMES=1`)

### Measured Breakdown (19 × 5s in-world windows)
- **FPS median:** **`21.3 fps`** (`47.0 ms/frame`, 1% low `14.7 fps` / `68.2 ms`, `7,353 draws/frame`)
- **Actual GPU graphics queue work:** **`24.13 ms/frame`** (~41.5 fps worth of work!)
- **Actual GPU compute queue work:** **`0.00 ms/frame`** (async compute unused)
- **Linux sysfs GPU utilization (`31:00.0`):** **`33.0%` median busy** (`5.0%` mem busy, `11,721 MB` max VRAM)
- **CPU submission prep:** `5.20 ms` median (max `8.00 ms`), copies only `0.10 ms / 0.30 MB`
- **CPU `ExecuteCommandLists` time:** `16.44 ms/frame` across 8 submissions/frame
- **CPU starvation (`a submission not yet sent`):** only `0.65 ms/frame` (CPU is **not** starving the GPU)

### Primary Smoking Gun Found: `15.3–20.1 ms/frame` Copy-Queue Stall!
```
20.585 ms  between lists (GPU idle air)
 ├─ 15.336–20.099 ms  "behind a wait for the copy queue" (8.3 waits/frame!)
 │    ├─ 6.66–13.00 ms  after layer: uploads into texture objects
 │    ├─ 6.00–6.66 ms   after layer: mip handles' copies
 │    └─ 2.82 ms        after layer: the present's copy
 ├─  3.44–4.16 ms     lists of one submission
 └─  3.14–3.68 ms     timestamp readbacks (profiler overhead only)
```
- **Root cause hypothesis:** `Host.copy_queue` (`crates/larp-gpu/src/host.rs:2996`) is a `D3D12_COMMAND_LIST_TYPE_COPY` queue. Without `RADV_EXPERIMENTAL=transfer_queue` (`LARP_RADV_TRANSFER_QUEUE=1`), RADV does not expose an independent SDMA transfer queue to `vkd3d-proton`, causing massive cross-queue fence-wait stalls (~2 ms × 8 waits = 15–20 ms/frame of dead GPU idle time).
- **Immediate experiment #1 (in progress):** `env LARP_RADV_TRANSFER_QUEUE=1 ./linux/dev-run.sh --release --gpus headless --profile-gpu`
- **Follow-up code experiment #2 (if `transfer_queue` still leaves bubbles on RDNA 4):** Inline small buffer/texture copies onto `queues[GRAPHICS]` (zero cross-queue fence waits, inspired by `larp`'s `LARP_INLINE_SMALL_COPIES`), or collapse the `tiles_fence ↔ copy_fence` ping-pong in `host.rs`.

### Secondary Bottlenecks Visible in Baseline
1. **Top actual GPU passes** (once the 20 ms bubble is gone):
   - `layer: FSR upscaling`: `1.03–1.09 ms` (native AA at 3440×1440)
   - `mesh c89489afd89ee7f0 + pixel 59b1ba494f18c894`: `0.92–1.17 ms`
   - `vertex b3ba0ef9ee352720 + pixel 7115e46a79c78f98`: `0.47–1.02 ms`
   - `layer: ray-tracing structure builds`: `0.56–0.69 ms`
   - `compute 6d7fe7745ab9c6d8` (`RaytraceVBuffer`): `0.47 ms` (VODKA reduced to `< 0.10 ms` by stripping unused `u252` atomics)
2. **CPU `ExecuteCommandLists` = `16.44 ms/frame`** (8 calls/frame, up to 32.5 ms).
3. **Async compute queue = `0.00 ms/frame`**.

---

## 4. Prioritized Optimization Roadmap (Ports from VODKA & LarpCity)

### Phase A — Zero Shader-Cache Invalidation (Pure `larp-gpu` / `larp-hle` / Runtime)
1. **Kill the `copy_queue` 15–20 ms stall:** Test `LARP_RADV_TRANSFER_QUEUE=1`; if RDNA 4 RADV still stalls on cross-queue copy fences, add an opt-in graphics-queue copy path (`LARP_INLINE_COPIES`) in `host.rs`.
2. **Submission & CPU/GPU overlap (from `vodka`):**
   - ~~`host/sendprep.rs` (`LARP_SEND_AS_PREPARED`)~~ — **ported, no gain at the window marker** (`tic-7f0c`, see below). Opt-in, default off.
   - `submitahead.rs` (`LARP_SUBMIT_AHEAD`) — offloads `ExecuteCommandLists`/`Signal`/`Wait` to a dedicated thread.
   - `list/thin.rs` (`LARP_DEFER_LISTS`) — thin command lists translated in parallel across many CPU threads.
   - `host/sweepfree.rs` (`LARP_SWEEP`) — non-blocking resource retirement.
3. **RT & Streaming (from `vodka`):**
   - `PREFER_FAST_TRACE` (`LARP_RT_FAST_TRACE`) on TLAS & static BLAS.
   - `dstorage/inflate_cache.rs` + `larp-deflate` (`libdeflate 1.27`) — fixes zoom/aiming streaming hitches & speeds up zlib 3×.
   - `mip_bias.rs` (`LARP_MIP_BIAS`) — sharper textures under FSR 4 Quality/Balanced.
   - `detile_gpu.rs` — GPU compute detiling for streamed BC mips.

### Phase B — Shader / RT Wins (One-Time Shader Cache Rebuild, Test Carefully on RADV RDNA 4)
1. Strip unused `u252` debug atomics from the 6 `RaytraceVBuffer` replacement shaders (`6d7fe7745ab9c6d8`, etc., from `vodka/shaders/replace`).
2. `emit/meshexact.rs` (`LARP_MESH_EXACT`) — exact runtime `setMeshOutputCounts` for RDNA 4 mesh shaders.
3. `emit/f16native.rs` (`LARP_F16_NATIVE`) — shorter exact SM 6.6 `f32→f16` narrowing.
4. `lto = "fat"` + LLVM PGO once major code changes settle.

### Phase C — 2-GPU Offload Architecture (Asymmetric "Bitch Work" Split)
- **Target topology:** GPU #1 (`31:00.0`) = Game Rendering + RT + Upscaling; GPU #2 (`63:00.0` in `dual-headless`, or `43:00.0` in `dual-monitor`) = **FSR 4 Frame Generation + HUD/Overlay Composition + Swapchain Presentation** (and optionally `detile_gpu.rs` / BCPack decompression).
- **Why the seam is already clean in `MiniXS`:**
  - `dlssfg.rs` already snapshots `depth` + `motion_vectors` at upscaler dispatch (`dlssfg::dispatched`), copies final color + HUD planes at `dlssfg::present`, and runs FG + presentation on an async `pacer` thread.
  - `fsrfg.rs` already drives FSR 4 / 3.1 Frame Gen manually (`FFX_FRAMEGENERATION_FLAG_NO_SWAPCHAIN_CONTEXT_NOTIFY`) without AMD's replacement swapchain.
- **Cross-GPU transfer design (vkd3d-proton safe):**
  - Create a second `ID3D12Device` on adapter #2 via `adapter.rs`.
  - Transfer the 3–4 compact surfaces (`color`, `depth`, `motion_vectors`, optional HUD — ~20–35 MB/frame, <1 ms on x16 PCIe) via a cross-adapter shared heap if supported by `vkd3d-proton`, with a rock-solid fallback to a double/triple-buffered pinned host-RAM `READBACK` → `UPLOAD` ring driven asynchronously by GPU #1's copy queue → GPU #2's copy queue.

---

## 5. Experiment Log

| Date | Build / Config | Area | Median FPS | Median ms | 1% Low | GPU Busy (log / sysfs) | Notes |
|---|---|---|---|---|---|---|---|
| 2026-12-12 | `dev-fast` (no LTO), `headless` (`31:00.0`), native `3440×1440`, RT ON | Home | 19.2 fps | 52.1 ms | 15.6 fps | N/A | Initial smoke test (`10,448 draws/frame`, `7.4 ms` CPU prep) |
| 2026-12-12 | `release` (ThinLTO), `headless` (`31:00.0`), `--profile-gpu`, native `3440×1440`, RT ON | Home | 21.3 fps | 47.0 ms | 14.7 fps | `24.1 ms` / `33%` | **Found `15.3–20.1 ms` copy-queue wait stall!** |
| 2026-12-12 | Same + **`LARP_RADV_TRANSFER_QUEUE=1`** (`RADV_EXPERIMENTAL=transfer_queue`) | Home | **27.5 fps** | **36.4 ms** | **23.1 fps** | `20.6 ms` / **`84%`** | **+29.1% median FPS, +57.1% 1% low!** Copy-queue wait dropped `15.3 → 3.7 ms`; CPU wait-for-GPU `13.1 → 0.0 ms`. New top bubbles: `4.22 ms` CPU starvation (`submission not yet sent`), `3.70 ms` remaining copy-queue waits, `3.50 ms` intra-submission list gaps (`3.01 ms` is profiler overhead). Enabled `LARP_RADV_TRANSFER_QUEUE=1` by default in `linux/dev-run.sh`. |
| 2026-12-12 | `tic-f777`: `LARP_INLINE_SMALL_COPIES=512` (KiB), `release`, `31:00.0` | Home (10.8k draws) | 20.9 fps | 48.0 ms | 15.2 fps | `27.7 ms` / `79%` | Exposed that `heapfeed` pushes **~16,000 tiny copies/frame** across ~8.8 sends (>512 KiB/send), so 6.9/8.8 sends spilled back to `copy_queue` (`5.15 ms` copy wait). |
| 2026-12-12 | `tic-f777`: `LARP_INLINE_SMALL_COPIES=16384` (16 MiB), `release`, `31:00.0` | Home (12.2k draws) | 19.0 fps | 52.6 ms | 15.8 fps | `31.6 ms` / **`83%`** | Inline copies ran 7.8×/frame: cut `copy_queue` waits `6.9 → 1.0/frame` (`5.15 → 2.64 ms`) and improved p99 (`65.85 → 63.10 ms`) despite +1.4k more draws, **but** moving 16k copies off parallel SDMA onto `GRAPHICS` cost `3.27 ms` directly on `GRAPHICS`. Defaulted `LARP_INLINE_SMALL_COPIES` to opt-in `off`. Confirmed `GPU_UPLOAD` (ReBAR) is `supported=true` on R9700/RADV — **`LARP_HEAP_DIRECT=1` (`vodka/crates/larp-gpu/src/heapfeed/direct.rs`)** is the real way to eliminate all 16k copies without shifting work to `GRAPHICS`! Also exposed **`7.83 ms/frame` `a submission not yet sent`** (CPU starvation) as the #1 remaining bubble at 12k draws. |
| 2026-12-12 | `tic-7f0c`: `LARP_SEND_AS_PREPARED=0`, `release`, `31:00.0` | Window marker (12.3k draws) | 21.6 fps | 46.4 ms | 19.1 fps | `27.8 ms` / `89%` | Steady 35 s only. Unsent wait `6.27 ms`, copy-queue wait `5.96 ms`. |
| 2026-12-12 | `tic-7f0c`: `=1` (min weight 256) | Window marker (12.2k draws) | 21.8 fps | 45.8 ms | 19.5 fps | `27.4 ms` / `88%` | Same ms per draw as OFF. Within the run, the windows that split took `46.5 ms`, those that did not `45.8 ms`. |
| 2026-12-12 | `tic-7f0c`: `=1`, `LARP_SEND_AS_PREPARED_MIN_WEIGHT=16` | Window marker (12.5k draws) | 21.4 fps | 46.7 ms | 19.3 fps | `27.7 ms` / `88%` | ~6.7 of 8 submissions split per frame. Unsent wait `7.22 ms`: not reduced. |
| 2026-12-12 | `tic-7cac`: new automated baseline, `release`, `31:00.0`, timers on | Balcony, neighborhood (13.4k draws) | **18.7 fps** | 53.4 ms | 17.1 fps | `30.4 ms` | Median of 3 runs. Unsent wait `10.2 ms`, copy-queue wait `6.0 ms`. |

### Splitting submissions does not shrink the unsent wait (`tic-7f0c`)
- ms per 1,000 draws: OFF `3.76`, ON `3.76`, ON with min weight 16 `3.73`. One launch per setting, so differences this small are noise.
- With nearly everything split, early groups went out a summed `2.5 ms`/frame ahead of their call's last group, yet the unsent wait stayed at `6.3–7.2 ms`. Safety counters stayed 0.
- **Reading (inferred, not measured):** the GPU runs dry while the title's thread is *outside* our submission preparation. Getting the title's calls back sooner is the next lever: `LARP_SUBMIT_AHEAD` (`tic-ee16`) targets the `~7.3 ms`/frame the title spends inside `ExecuteCommandLists`.

### What limits the neighborhood view: draw recording (`tic-2940`)
A temporary build added a busy delay to one step at a time (never committed; `linux/bench.sh`, timers on). Two runs of that build with no delay: `54.05` and `54.25 ms`; treat ±0.5 ms as noise.

| Step changed | Change per frame | Frame time | Growth |
|---|---|---|---|
| Title's submitting thread, after its work | `+3.4 ms` | 53.15 ms | none |
| Same | `+6.8 ms` | 54.00 ms | none |
| Same, before its work (holds the submission back too) | `+3.4 ms` | 55.05 ms | `+0.9 ms` |
| Each draw call, `0.9 us` | about `+1.7 ms` on each of 8 recording threads | 57.50 ms | `+3.4 ms` |
| Each draw call, `1.8 us` | about `+3.4 ms` on each of 8 recording threads | 59.90 ms | `+5.8 ms` |
| Extra copy-queue work, 64 MiB a send | copy-queue wait `+3.4 ms` | 53.95 ms | none |
| Internal resolution halved (`LARP_UPSCALER_SCALE=0.5`, 1728x720) | a quarter of the pixels | 54.05 ms | none |

- **Recording draws is the critical step, with leverage:** every 1 ms added per recording thread costs 1.7-2 ms of frame. A likely reason (not measured here) is that the title records in phases and waits for the slowest thread of each, as VODKA's `list/thin.rs` describes.
- **The GPU is not the limit here**, although it shows about 80% busy and `30 ms` of graphics queue time. Lower resolution gains nothing in this view.
- **The submitting thread has at least `6.8 ms` of slack**, so `LARP_SUBMIT_AHEAD` (`tic-ee16`) should gain nothing here. This replaces the reading under `tic-7f0c` above.
- **The copy-queue wait is slack too:** shortening it alone (`tic-1c91`) should gain nothing here until recording is faster.
- Delays show what a slowdown costs. A speed-up gains the same only until another step becomes the limit.
- Next: `tic-1f25` (thin lists) and anything that makes one draw cheaper to record.

### The opt-in switches already in `perf_flags.rs` gain nothing here (`tic-742a`)
One run each, timers on. Draws vary a little between runs, so compare ms per 1,000 draws; six runs with no switch gave `3.99-4.07`.

| Switch | FPS | Frame time | ms per 1,000 draws |
|---|---|---|---|
| none | 18.80 | 53.30 ms | 4.03 |
| `LARP_FAST_HEAP_TABLES=1` | 18.60 | 53.70 ms | 4.00 |
| `LARP_OPT_VIEW_MIRROR=1` | 18.65 | 53.60 ms | 4.02 |
| `LARP_OPT_LIST_REUSE=1` | 18.40 | 54.30 ms | 3.98 |
| `LARP_OPT_COPY_BATCH=1` | 18.50 | 54.10 ms | 4.00 |
| all four | 18.55 | 53.95 ms | 3.97 |

- All within noise; a combined gain of about 1% cannot be ruled out. Left off.
- `LARP_OPT_COPY_BATCH` does cut the copy-queue wait (`6.2` to `4.6 ms`) and the unsent wait (`10.3` to `8.2 ms`), and the frame stays the same: more evidence that those waits are slack (`tic-2940`).
- Screenshots of all six runs match, with no black or missing textures in this one view.

### Deferred lists (`LARP_DEFER_LISTS`, on by default): +29% in the neighborhood view (`tic-1f25`)
VODKA's thin lists: the title's list calls only write down their arguments, and 8 threads of ours translate them. One run each, card timers on unless noted; neighborhood view, `13.2-13.6k` draws.

| Run | FPS | Frame time | p1 power (median) |
|---|---|---|---|
| off (3 runs) | 18.10 / 18.30 / 18.45 | 55.30 / 54.75 / 54.15 ms | 151 W (one run) |
| on, 8 threads (3 runs) | 23.60 / 23.80 / 23.80 | 42.40 / 42.05 / 42.00 ms | 209 W |
| on, 4 / 12 / 16 threads | 24.10 / 23.65 / 23.55 | 41.45 / 42.40 / 42.40 ms | 210 W |
| on, normal priority | 23.60 | 42.35 ms | 210 W |
| no card timers: off | 18.95 | 52.80 ms | |
| no card timers: on | 24.70 | 40.45 ms | |

- **CPU and GPU are now nearly tied in this view.** p1 shows 100% busy (84% before) and sits at its 210 W cap (set outside this project), but half internal resolution (`LARP_UPSCALER_SCALE=0.5`) cuts GPU work from `28.9` to `21.5 ms` and the frame only from about `42` to `40.9 ms`. So the CPU side needs about `41 ms` too, and `gpu_busy_percent` alone does not show a GPU limit.
- Of the `42 ms` on the graphics queue, `29 ms` is work and `6.4 ms` is waiting for the copy queue, which used to be slack (`tic-2940`) and may not be now.
- Runs spread more with the switch on: `40.80-42.40 ms` over 7 runs of the same settings. Treat less than `1.5 ms` as noise, and repeat.
- Thread count and priority make no measurable difference.
- Submissions wait about `4.7 ms` a frame for translation with 8 threads, `13 ms` with 4, and the frame is the same: slack.
- **Check the picture, not only the fps.** The first run gave `39.60 ms` because `list::with_recording` did not know the new lists and ray tracing builds were dropped without a word: shade too bright, `64 MB` of ray tracing memory instead of `620 MB`. Fixed; such a drop is now a warning in the log.
- MiniXS differs from VODKA here: the two UAV clears are written down too, and a draw holds a persistent table's lock while its whole list is built (VODKA copies the entries first).
- On by default since 2026-12-12, after a 12-minute play session without a crash (median 32.4 fps at native 3440x1440). `LARP_DEFER_LISTS=0` turns it off; baselines from before then were taken with it off. Check after the change, 300 W, no card timers: `24.65 fps / 40.55 ms` by default, `18.75 fps / 53.30 ms` with `0`.

### p1 power cap, 210 W against 300 W (`tic-1f25`)
| | 210 W | 300 W |
|---|---|---|
| deferred lists on | 42.05 ms (median of 7, 40.80-42.40) | 40.10 / 40.10 / 40.85 ms |
| deferred lists off | 54.15 / 54.75 / 55.30 ms | 54.90 ms |
| p1 power (median), clock (mean), lists on | 210 W, 2.94-2.96 GHz | 260 W, 3.16-3.23 GHz |
| graphics queue work, lists on | 28.9-29.1 ms | 27.9-28.0 ms |

- About `2 ms` (5%) with deferred lists on, nothing with them off, where p1 never reaches 210 W.
- The cap comes from the user's `gpu-power-limit.service` and returns to 210 W at every boot. Read `power1_cap` before comparing runs.

### Fast-trace ray tracing builds gain nothing (`tic-5b28`, not merged)
Tried `PREFER_FAST_TRACE` on top levels (`1`) and also on bottom levels without updates (`all`), with deferred lists on.

| Mode | Frame time | Graphics queue work |
|---|---|---|
| off (4 runs) | 41.90 / 42.40 / 42.30 / 40.80 ms | 28.9-29.1 ms |
| top levels (1 run) | 42.45 ms | 28.9 ms |
| all (4 runs) | 41.05 / 41.05 / 42.30 / 42.45 ms | 29.0-29.1 ms |

- The title already asks for fast traces on most static structures (flags `0x14`, `0x6`, `0x7`) and some top levels (`0x4`). What is left is skinned geometry rebuilt with updates (`0xb`, `0x2b`), where it asks for fast builds on purpose, and about 1,000 compactable ones (`0xa`).
- VODKA reports that the bottom-level form can make structures too large for the title's fixed slots and leave holes in shadows. With no gain, the switch was not kept.

### One lock held up the title's recording threads: `LARP_FEED_SHARDS` (`tic-8364`)
`perf` and stack samples of the neighborhood view: the title's five recording threads slept and woke about 14,000 times a second each. More than half of those waits were on the one lock of `heapfeed.rs`, which every announced write of the graphics heap takes (about 18,500 a frame there, 9,400 at the street corner). `LARP_FEED_SHARDS=8` gives threads feeds of their own, numbered so that a submission sends all copies in order. Averages of 3 runs (neighborhood, first two rows) or 2, p1 at 300 W, no card timers:

| `LARP_FEED_SHARDS` | `LARP_OPT_COPY_BATCH` | Neighborhood fps / frame / 1% low | Street, still: fps / 1% low |
|---|---|---|---|
| 1 | 0 | 25.4 / 39.5 ms / 22.0 | 35.5 / 32.3 |
| 8 | 0 | 27.7 / 36.1 ms / 26.1 | 33.5 / 31.1 |
| 1 | 1 | 25.1 / 39.9 ms / 22.2 | 38.0 / 33.7 |
| 8 | 1 | **31.9 / 31.3 ms / 30.4** | 36.2 / 32.9 |

- The lock's waits fell from over half of those threads' waits to under 1%, and their wake-ups from about 14,000 to 3,200 a second. 16 feeds do no better than 8.
- **Shards alone make a GPU-limited place slower** (street walk 35.2 to 32.8 fps). With card timers the GPU's own work is the same (24.2 / 24.6 ms), the wait for the copy queue grows from 3.2 to 5.1 ms. Copies from eight arenas instead of one is a possible reason, not confirmed.
- `LARP_OPT_COPY_BATCH=1` makes up for it. It gained nothing in `tic-742a` because the CPU was the limit then. It joins only copies that touch on both sides (about 10 of 9,400), so its gain is from the order and from one list with barriers.
- At the street corner shards with batching are still slower than batching alone (36.2 against 38.0).
- Next: bridge small gaps as VODKA's `heapfeed.rs` does (`LARP_HEAP_COALESCE`). Copies no more than 4 KB apart make about 130 blocks at the street corner, about 1 MB a frame of gaps.
- With shards, upscaling gains in the neighborhood view (40-41 fps on the overlay against 28 native).
- `ntsync` against `fsync`: no difference (40.75 / 40.55 ms against 39.55 / 40.35 ms). One early run at 38.05 ms was noise.
- About 270 MB more shared memory with 8 feeds.
- Both on by default since a ten-minute play session (driving, streets, the house): native median 33.6 fps, 92% of five-second samples at 30 fps or more, against 32.4 fps and 65% the same day without them (another route).

### The heap's small writes as parcels a shader unpacks: `LARP_HEAP_SCATTER` (`tic-1c91`)
The neighborhood view sends about 18,500 small copies a frame (the street corner 9,400), 2.2-3.3 ms of copy-queue wait with card timers.

- **Joining close copies across the gaps between them, as VODKA does (`LARP_HEAP_COALESCE`), is not safe here.** About 97% of the small copies go to frame heap 1. Reading the card buffer back (diagnostics, `LARP_HEAP_CHECK=1`) and holding it against what was sent shows that shaders write frame heap 1 too: 5,000-12,000 grains of 256 bytes a look, in both test views, 70-2,500 of them covered by no narrow UAV a list declared (one view covers the whole heap). A filled gap would overwrite them with title memory. The heap's other parts outside frame heaps 4 and 5 showed none.
- `LARP_HEAP_SCATTER=1` packs the small writes of a submission into one parcel (about 5 a frame) that a compute shader on a queue of its own writes to their places; nothing else is touched. Same read-back check: no byte differs outside frame heap 1 and the card's own heaps.
- The number of copies was not the main cost. With large copies (about 28 MB a frame) on the new queue as well: neighborhood even, street 3% slower. Copy-queue wait 2.9 to 2.7 ms at the street, 3.3 to 2.2 ms in the neighborhood.
- Large copies back on the copy queue, and sends made as soon as 1 MiB of them waits (`LARP_HEAP_EARLY`), gain a little. Early sends without parcels gained nothing (one run each). Median fps, averages of 2 runs, p1 at 300 W, no card timers:

| View | Mode | Off | On |
|---|---|---|---|
| Neighborhood | native | 31.8 | 32.7 |
| Neighborhood | performance | 40.1 | 40.8 |
| Neighborhood | ultra performance | 40.2 | 40.7 |
| Street, still | native | 35.9 | 36.7 |
| Street, still | performance | 44.5 | 44.7 |
| Street, walk | native | 35.9 | 35.8 |

- Only the two native still views are clear of the spread between runs.
- On by default since a 15-minute drive in four upscaler modes (2026-12-13): no crash, median 36.6 fps; 26 `regions` errors, nearly all after the mode changes (`tic-ab4b`).
- **The neighborhood view stops at about 40-41 fps whatever the render resolution**: performance and ultra performance are the same, with the card at 85%. More there has to come from the CPU side or from card work that does not scale with resolution.
- `linux/bench.sh --set upscaler_mode=performance` measures a mode without changing the user's settings.

### Ideas on and off within one run: `linux/try.py`, `LARP_TRY` (`tic-de2e`)
Two launches of the same build differ by up to 1 ms. `LARP_TRY=<idea>,...` switches ideas on for 3 s in turn with 3 s without any between, and each stretch is held against its neighbours. An idea that does nothing came out at `-0.04 +-0.06 ms`. One launch, 2.3 minutes. Neighborhood view, ultra performance:

| Idea | Change of the frame | GPU busy (about 85% without) |
|---|---|---|
| draws touch one pixel (`no-pixels`) | +0.13 +-0.22, -0.03 +-0.30 ms | 84% |
| and compute over a surface runs one group (`no-gpu`) | -0.27 +-0.30, -0.32 +-0.18 ms | 76-77% |
| the title's 12 MB pool not sent at all | -0.11 +-0.30 ms | 85% |
| large heap writes without the 4 KiB blocks sent before with the same bytes | **+1.42 +-0.64 ms** | 85% |

- **The CPU side is the whole limit in this view**: pixels and screen compute that cost next to nothing gain at most about 0.3 ms.
- `gpu_busy_percent` still says 76% then. It is no measure of how much room the card has.
- **Leaving out repeated heap writes loses.** The first is the ceiling for the block that repeats most. Counted against what the same place got before: small writes 0.2% the same (frame heap 1, nearly all of them); the 12 MB pool 98%; large writes to transient pages 57%, to frame heap 1 49% (not safe to leave out: shaders write there too); frame heaps 2 and 3 0-2%. Reading and comparing costs the title's threads more than sending. The code is in commit `d8ce105` and taken out after it.

### What the threads do over a frame: `linux/threads.py` (`tic-42f8`)
Records the thread switches of the running game (no root needed), draws the busiest threads as lanes over 100 ms, and counts who runs while few do. Neighborhood view, ultra performance, frames of 25.6 ms, medians over 80 frames:

- The title's eight recording threads work in one burst a frame. Half of them are done 9.0 ms into it, the last 14.9 ms into it: one long list is recorded alone for 5.6 ms.
- The eight threads that translate lists (`LARP_DEFER_LISTS`) are all busy through the burst and end 21.1 ms after its start. The next burst starts a median of 4.7 ms later.
- 17 threads run on average; for 7% of the time 4 or fewer do, mostly while such last lists end.
- More translating threads still gain nothing: frames of 24.50 / 25.21 ms with 8, 25.26 / 25.01 ms with 16 (`LARP_THIN_THREADS`).
- That the chain is recording, translation, next frame is read from the picture, not proven.

### Whose code the busy threads run (`tic-42f8`)
`perf` over 12 s, user-mode cycles, neighborhood view, ultra performance, 40 fps:

| Threads | Share of all samples | The title | MiniXS | vkd3d-proton (`d3d12core`) | RADV |
|---|---|---|---|---|---|
| 8 recording threads | 17% | 59% | 33% | under 1% | under 1% |
| 8 translating threads | 23% | - | **79%** | 8% | 8% |

- Drivers are not the cost of a draw, our own translation is. Its largest parts, as shares of those threads' time: `State::table_lists` 13.6%, `State::bind` 5.9%, `execute_indirect` 5.2%, `list_entry` 4.4%, `Memo::find` 4.1%, `pieces::answer` 4.1%. Reference counts (`Arc`) and locks stand out among the single lines: 4.1%, 2.7% and 1.9%.
- On the recording threads: writing descriptors (`placed_record` 4.5%, `create_cbv` 1.7%, `shape_number` 1.7%), `object::add_ref` 2.4%, `thin::execute_indirect` 1.7%, the heap's announcements about 3%.

### Shared counts and locks on the per-draw path (`tic-a833`)
- **Remembering more lookups has little left to give.** Per frame in the neighborhood view: 22,490 table lists built and 35,825 binds that found one standing. Of 15,477 lists built from the one before at their slot, 694 (4%) came out the same; a third of all entries are carried over already.
- 16% of the translating threads' samples and 10% of the recording threads' lay right behind a locked instruction, most on memory several threads change: one count of all draws (3.8%), the reference count of the fed heap's one copy (2.3%), the read lock of the pieces' table (about 4%), the stripes of descriptor records, and the reference counts of pipelines and resources named again and again in a list. Some values that are only read lay on the same line as such a count (`SEQ` beside `RANGE` in `heapfeed.rs`).
- Now: counts and the pieces' lock per thread (`crate::perthread`), no reference count for the fed heap, 1,024 stripes in place of 64, each object kept once per recording (256 places), shared values on lines of their own.
- Within one run (neighborhood, ultra performance): **-0.66 +-0.16 ms** a frame, without the values moved to lines of their own, which both sides had. The next build's stretches without any idea ran at 23.0 ms (43.5 fps), against 24.0-25.3 ms in the day's earlier launches.
- Native, one launch each: neighborhood 33.1 fps (32.6-32.8 before), street 37.1 (36.6-36.8): within noise, the card is the limit there.
- Fetching a table's records from memory when it is bound, ahead of its draw: `+0.05 +-0.12 ms`, not kept.

### Leaving draws out before translation: no gain (`tic-de2e`)
- `LARP_TRY=cut30,cut60,cut90,cut-all` leaves out that share of the draws of things as the title records them, the same ones each frame (pipeline, buffers, counts). Full-screen draws, compute, copies and ray tracing stay. Neighborhood, ultra performance, 3 s stretches within one run:

| left out | draws run a frame | frame | change |
|---|---|---|---|
| none | 13,064 | 23.34 ms | |
| 30% | 7,801 | 23.37 ms | +0.11 +-0.27 ms |
| 60% | 4,916 | 23.67 ms | +0.15 +-0.47 ms |
| 90% | 1,359 | 23.59 ms | +0.17 +-0.18 ms |
| all | 353 | 23.55 ms | +0.18 +-0.33 ms; second run -0.14 +-0.19 ms |

- Two to six stretches each, 0 errors. With all left out the translating threads are busy 26% of the time in place of 56%, and the frame takes as long: **at this view neither translation of draws nor drawing them sets the frame time.** The title's recording threads stay as busy (39% and 41%), as do its workers.
- Not shown by this: which of the title's threads or waits does set it, and whether our hooks inside them cost part of it.
- `LARP_TRY=census` names the draws: every pipeline carries the title's shader names. Of 13,289 a frame: shadows 35%, general textured 26%, foliage 11%, depth only 9%, skinned 6%, vehicles 5%, terrain 2%. Sorted by words in the names, so roughly.

### What sets the frame time: the title's own job threads (`tic-2ea5`)
- `linux/chain.py` records the title's waits and wakes (`LARP_WAITLOG`), processor switches and samples on one clock, and walks back from the last present over who woke whom. Through all frames without a break: starting anew at each present shows only the end of each frame (there the translators fill 16 of 24 ms) and contradicts the cut draws above.
- Neighborhood, ultra performance, two recordings (124 frames of 24.2 ms, 122 of 24.5 ms; recording itself costs about 1 ms):

| the chain, ms a frame | first | second |
|---|---|---|
| the title's 13 job threads | 17.6 | 19.4 |
| the translating threads | 0.1 | 0.1 |
| on a processor, all threads | 18.6 | 18.1 |
| off the processor in the middle of work | 4.1 | 4.7 |
| from a wake to running | 1.6 | 1.7 |

- Whose code runs in it: the title's 80% / 85%, ours 13% / 10%. No hot spot: 1,700-1,850 of the title's functions, the first ten 9-10% of the samples.
- The job threads over 5 s: 0.43 instructions a cycle (the translators 0.84) at 3.55 GHz (the processor's most is 4.37): they mostly wait for memory. 221 million cache lines came from memory, 281 million from a shared or another core's cache.
- Off the processor in the middle of work: 55-60 gaps a frame, most of them given up by the thread itself, not pushed off (0.4 ms). In what is not known: no wait of the title's imports and no call into the layer.
- Not known to the chain: polling of memory, and work handed on without a wake.
- Untried: the job threads are bound to no cores (`thread placement: the host's cores are all alike`), and this processor has eight separate L3 caches of 16 MB.
- `bench.sh` never noticed a running game: the process is named after its main thread, not `MiniXS.exe`. Now matched by its program.

### Threads kept on cores of their own: 43 to 53 fps where the CPU is the limit (`tic-786e`)
- Neighborhood, ultra performance, 3 s stretches within one run, two runs, 0 errors. Until now nothing is bound on this host (its cores are all alike).

| where threads run | frame | fps | change | stretches |
|---|---|---|---|---|
| anywhere (as now) | 23.16 ms | 43.2 | | 12 |
| each of the title's 13 job threads on a core of its own | 21.44 ms | 46.7 | -1.85 +-0.33 ms (first run -1.80 +-0.17) | 3 |
| and all other threads on the other 19 cores | 19.99 ms | 50.0 | -3.19 +-0.25 ms | 4 |
| and the recording and translating threads each on one of those | 18.80 ms | 53.2 | -4.34 +-0.32 ms | 4 |
| the job threads anywhere on 8 cores (16 hardware threads) | 22.95 ms | 43.6 | +0.08 +-0.53 ms | 3 |
| anywhere on 16 cores | 22.31 ms | 44.8 | -0.92 +-0.44 ms | 2 |
| on 16 cores, all other threads on the other 16 | 21.82 ms | 45.8 | -1.16 +-0.18 ms | 3 |

- Staying on one core and having it to itself is what helps; being near each other alone does not. Likely warm caches and no sharing of a core's two hardware threads; not measured apart.
- The title's own requests tell its threads apart: console processors 0-7 for eight job threads, 8-12 for five more (priority 1) and for the recording threads (priority 0). The last group found one thread more than the eight known.
- On by default since 2026-12-13, after the user's half-hour session with it (balanced and native, 0 crashes). `LARP_PIN_THREADS=0` turns it off. Check runs with the default: ultra performance 51.6 fps / 19.4 ms, 1% low 37; 0 errors.
- 28 Linux threads (no thread of Windows's, so not seen by us) may still run on the job threads' cores.
- Not tried: the street side by side, loading, other processors.

### With pinning the card is the limit at native (`tic-786e`)
- Balcony, native, card timers on: 26.9 fps / 37.3 ms, and the CPU waits 13.3 ms a frame for the card (0 before). Without timers 32.6 fps / 30.7 ms. Timers cost about 6 ms a frame here.
- Within one run (`linux/try.py --mode native`): draws that touch one pixel `-11.62 +-0.36 ms` (52.7 fps); and one group for compute over a surface `-12.00 +-0.32 ms` (53.1 fps). Both end at the CPU's 19 ms, so 12 ms is what can be gained before the CPU limits again, and pixels alone are worth at least that.
- Of 28.0 ms on the graphics queue the 30 or so heaviest entries hold 14 ms, the rest is spread over some 1,500 kinds. Passes that overlap on the card are not told apart, so these are rough:

| group | ms |
|---|---|
| trees (`Octa*`: 7115e46a 1.68, 59b1ba49 1.08, 659fe9ca 0.58, 4a399c41 0.17) | 3.5 |
| foliage props (6539386a 1.05, 64ea0f34 0.53) | 1.6 |
| compute, 12 heaviest | 4.2 |
| FSR 4 | 1.0 |
| ray tracing structure builds | 0.75 |
| tiled lighting (1cd9bc63 0.38, a9a0b814 0.31) | 0.7 |

- The queue still stands 2.1 ms a frame behind waits for the copy queue, which counts now that the card is the limit.
- VODKA has rewritten shaders for about 4 ms of these that this repo lacks; tried below, not kept.

### f32 to f16 by the card's own instruction: 33 to 38.5 fps at native (`tic-ce22`)
The tree shaders were 73-81 KB of DXIL from console programs no bigger than the foliage props' (22 KB): they compute in 16-bit floats, and each result was rounded to f16 with 27 (toward zero) or 43 (to nearest even) integer operations, because a host's `f32tof16` may round as it likes. Now one conversion each, under RADV only (`LARP_RDNA_FLOAT` bit 16).

- Every one of the 2^32 inputs compared on p1 (Mesa 26.2.8, vkd3d-proton 3.2 of GE-Proton11-17): `legacyF32ToF16` is the console's rounding toward zero, a native `fptrunc` its rounding to nearest even, NaNs, infinities and denormals included. `legacyF16ToF32` is exact too. A test on the card samples this again (`host_f16_rounding_is_the_consoles_on_radv`): run it after a driver change.
- Balcony, native, one build, `LARP_RDNA_FLOAT=15` against `31`, two runs each, alternated:

| | old | new |
|---|---|---|
| fps, no timers | 32.80 / 33.05 | **38.65 / 38.50** |
| frame, ms | 30.50 / 30.25 | 25.90 / 25.95 |
| 1% low, fps | 31.1 / 31.4 | 36.0 / 36.2 |
| graphics queue, ms (timers on) | 28.31 / 27.99 | 23.88 / 23.99 |
| pixel 7115e46a, trees | 1.68 / 1.68 | 0.20 / 0.20 |
| pixel 59b1ba49, trees | 1.13 / 1.11 | 0.13 / 0.13 |
| pixel 659fe9ca, trees | 0.58 / 0.58 | 0.07 / 0.07 |

- The other 1.2 ms or so is spread over other shaders; about 5,900 of the 19,000 saved ones have a native half now. 7115e46a went from 73 to 26 KB.
- Screenshots: an old and a new run are as alike as two old ones. No errors in any run. 125 saved shaders fail the DXIL validator, the same ones as before.
- The translator changed, so the first start translates everything again: 5 minutes to the world, once.
- Not looked at: other scenes, other Mesa versions, other cards.

### Two cards in one program: possible through system memory (2026-12-13)
A test program with a D3D12 device on p1 and one on p2, GE-Proton11-17, both cards otherwise idle, two runs, with `RADV_EXPERIMENTAL=transfer_queue` as `linux/dev-run.sh` sets it. One picture is 3440x1440 at 4 bytes a pixel, 19.9 MB.

- vkd3d-proton refuses heaps shared between programs or cards (`CreateHeap` with `SHARED`, with or without `SHARED_CROSS_ADAPTER`: not implemented), so no card reads the other's memory directly. A fence made for sharing opens on the other card; waiting on it there was not tried.
- `OpenExistingHeapFromAddress` on one piece of system memory works on both cards, and the data arrives intact.

| one picture | graphics queue | copy queue |
|---|---|---|
| p1 to memory | 1.3 ms | 1.1 ms |
| memory to p2 | 1.1-1.2 ms | 1.1 ms |
| p1 to p2, one after the other, waits on the CPU | 2.6 ms | 2.2 ms |
| 64 KiB p1 to p2 (the waiting alone) | 0.7 ms | 0.7 ms |

- Without that setting the copy queue takes 2.9-3.2 ms each way, 6.4-7.1 ms end to end. Not measured while a game runs on p1.

- The slots run at PCIe 4.0 x16 (the cards' own links report 5.0).
- What p2 could take off p1 by generating frames (`tic-4ccc`): FSR 4 frame generation, 2x, costs p1 2.0 ms a frame at native. Balcony, `--quick`, no timers: 38.5 / 39.0 fps without, 36.2 / 35.75 of the title's frames with it (25.8 against 27.8 ms). That is the most a perfect split gives back; picture, depth and motion vectors at full size (some 60 MB) would cost about 4 ms on p1's graphics queue, so only copies on the copy queue could leave a gain.
- D3D12 lists the cards in the order monitor, another card, p1, p2 (by memory held on each, 2026-12-13); the order may change with a boot.

### p2 runs p1's command buffers (`tic-bec0`, 2026-12-13)
`linux/twin/twin.c`, preloaded into the game, stands between RADV and the kernel: p2 gets a twin of each of p1's buffer objects at the same virtual address, and the same submissions. The game, Proton and RADV know of one card. It can send either card empty work in place of a submission.

- The two cards' `AMDGPU_INFO_DEV_INFO` are the same in every word.
- Test program (`linux/twin/test`: a compute shader into 64 MB, a triangle into a 1024x1024 target, both read back): right on p2 alone in 242 of 242 rounds, on both in 175 of 175; with empty work on both, wrong in 632 of 632.
- The game, balcony, native, `--quick`, one run each, no errors in its log, no kernel messages, no submission refused:

| work goes to | fps | p1 busy | p2 busy |
|---|---|---|---|
| p1 alone (no library) | 38 | 100% | 0% |
| both, the same frames | 14.6 | 61-68% | 100% |
| p2 alone | 12.2 | 6% | 100% |

- The picture of the run on p2 alone looks right (one screenshot).

p2 is as fast as p1 once it reads nothing from p1's memory (balcony, native, `--quick`, one run each):

| what the CPU writes is | work goes to | fps | p1 / p2 busy |
|---|---|---|---|
| in p1's memory, p2 reads it there | p2 | 12.2 | 6 / 100% |
| the same, shaders by the copy engine (`RADV_PERFTEST=dmashaders`) | p2 | 19.1 | 7 / 99% |
| in the host's, all but 173 MB of descriptor heaps (`dmashaders,nosam`, `no_upload_hvv`) | p2 | 21.5 | 9 / 100% |
| the same, no library | p1 | 32.5 | 100 / 0% |
| **the same, each card its own descriptor heaps** | **p2** | **32.8** | 11 / 100% |
| **the same** | **both, the same frames** | **32.7** | 99 / 99% |
| all in each card's own memory, no switches | both | 11.0 | not read |

- "Its own": the program writes to ordinary memory; before each submission the library asks the kernel which pages changed (userfaultfd asynchronous write protection, `PAGEMAP_SCAN`) and writes the changed 64-byte pieces to both cards. 0.23 ms a look for 173 MB, about 50 looks a frame; 1.5-1.7 ms for all 1.8 GB, which starves both cards (large pages do not help; the cost follows the pages changed).
- The host-memory switches cost p1 alone 38 -> 32.5 fps.

Frames in turn (balcony, native, one run each; the same switches). A frame's graphics submissions end with one copy-engine submission by the same thread, the picture going out: the library changes cards there, and the display waits for the card that drew.

| the card whose turn it is not skips | result |
|---|---|
| every graphics submission | p1's graphics ring hung within 3 s: a shader read a bad address |
| the title's graphics draws and dispatches | p1's compute ring hung within 4 s, page faults on p2 |
| the title's draws | **37.4 fps** (31.5 just before, cards drawing the same frames); dark, streaks, no HUD in the screenshot |
| and surface dispatches of 60,000 groups or more | 35.7-36 fps; exposure right |
| and surface dispatches of 15,000 groups or more | 35.8-37 fps; exposure right, one clean screenshot |
| and all dispatches over surfaces | 28-29 fps; overexposed |
| and indirect dispatches | 26.9 fps; overexposed |

- Skipping is D3D12 predication (`crates/larp-gpu/src/turns.rs`) on a value the library writes differently to each card between frames. Copies, builds, MiniXS's own work and the compute queue run on both.
- Not proven: the hangs come from skipped dispatches in one dimension that keep the scene's data up to date (they stopped once those ran on both). Why skipping every surface dispatch is slower is not known; predication changes about 180 times a frame with the draws alone, 225 with the 15,000-group limit, at the same speed.
- A card that skips every frame hangs within seconds; one that draws every second frame did not, in four runs of 24 s.
- What a skipped frame costs (p1 draws every second frame, p2 idle, timers on, one run): graphics queue 28.3 ms for a full frame, 19.5 on average, so 10.8 for a skipped one; frame time 39.4 and 30.6 ms, so some 22 ms for a skipped one with its gaps. Of the 10.8, no single pass is above about 2 ms.
- In turn both cards are about 84% busy at 27 ms a frame. With no idle time that would be some 44 fps; the CPU allows about 52; p1 alone without the twin library's switches does 38.
- Open: the HUD flickers or is missing in screenshots, a card's previous frame is two frames old.
- Streaks in screenshots may be the screenshot's own: both cards write its buffer in host memory.

### Giving card memory back holds up every queue; not where the frame goes (`tic-ea08`, shelved)
- Test program on p1, graphics queue busy for 22 ms, then a 64 KiB copy on the copy queue, 40 rounds each: there after 0.11 ms; after allocating 32 MB 0.12 ms; after freeing 32 MB 20.1 ms, only when all graphics work sent before had finished (40 of 40). amdgpu's unmapping waits for all earlier work of the program, and later work on every queue waits for the unmapping.
- In game, balcony, native: RADV command buffers that grew (80 KiB, doubling) give their smaller blocks back when their allocator is reset, 60-80 a second 45 s into the world. Uploads the graphics queue waits for are there some 15 ms after the wait is put.
- Resetting allocators together every 4 frames: the heap's parcels are there after 6 ms in place of 14, plain copies after 14.4 in place of 15 (cause not known), frame time unchanged (26.6 ms against 26.2-26.5 in four runs without).
- Holding a submission back up to 1.5 ms until its uploads are there: -0.17 +- 0.38 ms. Leaving the waits out: page faults, graphics ring reset.
- At most 2.3 ms a frame was to be had (card timers on).

### VODKA's rewritten shaders gain almost nothing here (`tic-cfe0`, not kept)
Balcony, native, card timers, ms a frame on the card; two runs without, one with all seven, one with the foliage pair alone. Shaders left alone agree within about 1-2% across the four runs. No pipeline was missing while measuring.

| shader | translated | VODKA's |
|---|---|---|
| pixel 6539386a, foliage props | 1.05 / 1.20 | 0.78 / 0.89 |
| pixel 64ea0f34, foliage props | 0.54 / 0.53 | 0.45 / 0.44 |
| pixel 43e24028, textured | 0.18 / 0.18 | 0.20 |
| compute 940c2635, final gather | 0.48 / 0.49 | 0.47 |
| compute 2dc364df, final gather | 0.41 / 0.41 | 0.39 |
| compute 34fb51b8, temporal GI | 0.41 / 0.40 | 0.38 |
| compute f0c91b4d, material masks | 0.20 / 0.20 | 0.21 |

- The compute shaders, VODKA's gains on NVIDIA, save 0.04 ms together.
- The foliage pair saves 0.2-0.5 ms (about 1% of the frame), but foliage came out about 6% darker in both runs that had it, the rest of the picture about 2%. VODKA itself no longer uses any of the graphics shaders (`RETIRED` in its `shader_replace.rs`: black objects, red flicker in foliage, trees changing shape).
- Not tried: the tiled lighting's vertex shader 25ebc920, also retired, which needs VODKA's pipelines without a geometry shader.
- `LARP_SHADER_REPLACE=<folder>` tries a replacement without a build: copy `target/shader-replace`, add files compiled with the flags of `apps/larp/build.rs`.

### What is left on the CPU side: little that is cheap
Balcony, ultra performance, pinned, `perf` without root:
- Page faults (about 33,000 a second at native) are nearly all in DirectStorage's threads, not in the frame's.
- None of the process's 7.2 GB is on huge pages: this host gives them only to memory that asks (`transparent_hugepage/enabled` = `madvise`). 1.08 page walks per 1,000 instructions, 80% of them in the title's threads. At an assumed 30-60 cycles each that is 2-5% of all cycles. Untried; `always` needs root.

### Changing the upscaler mode in game logs stale buffer reads, with or without deferred lists (`tic-ab4b`)
`linux/bench/upscaler-modes.txt` switches native, performance, ultra performance, balanced, native in one run. One run each, p1 at 300 W, no card timers.

| `LARP_DEFER_LISTS` | `regions` errors | fps: native, upscaled, native again (windows with a switch left out) |
|---|---|---|
| 0 | 6 | 18.6 / 18.5-18.6 / 18.6-18.9 |
| 1 | 6 | 25.0-25.2 / 24.3-25.2 / 24.5-24.7 |

- Deferred lists are not the cause. The errors come one or two frames after the title makes its buffers again for the new size: a read of old memory overlaps a buffer just made there. Screenshots show no damage in any mode.
- Not reproduced: in a play session (deferred lists on, frame generation on) one such read of 303,104 bytes repeated every second frame from the last change until the end (2,048 times). Its effect on the picture is unknown.
- Upscaling gains no frame rate in this view in either setting: the CPU is the limit.
- Each change stops the game for about 2 to 6 seconds.

### Benchmark protocol: `linux/bench.sh` (`tic-7cac`)
- `--quick` (`tic-9f3f`) measures 15 s instead of 46: 90 s a run instead of 122. On the known case of `tic-ce22` it gave 32.5 / 32.9 against 38.6 / 39.2 fps (full: 32.8 / 33.05 against 38.65 / 38.5). For trying things; differences under about 2% need the full script.
- `env LARP_FOO=1 ./linux/bench.sh <label>` runs unattended in about 2 minutes: full screen, a frozen copy of the Home save (`~/.local/share/minixs/bench/saves/home`; the real save is never written), presses PLAYER, turns 180° to the neighborhood, waits for streaming, measures 8 steady 5 s windows, quits. Reports and screenshots go to `~/.local/share/minixs/bench/runs/`.
- Baseline on `65207e1` code, 3 runs: `18.70 / 18.70 / 18.75 fps`, `53.60 / 53.40 / 53.35 ms`, `13.2–13.4k` draws. Run-to-run spread is about 0.5%, so treat a change under about 1% as noise.
- `--no-card-times`: `19.4 fps / 51.4 ms`. The GPU pass timers cost about 2 ms a frame; compare only runs with the same setting.
- Splitting (`LARP_SEND_AS_PREPARED=1`) again gains nothing: `18.65` against `18.70 fps` with timers, `19.25` against `19.40` without.
- This view is heavier than the window marker below; numbers from the two are not comparable. The balcony's default and water views are near 30 fps and hide CPU gains.
- The idle camera takes over after roughly 50 s without pad input. The script presses D-pad down to prevent it.

### Earlier protocol: the window marker (by hand)
- Home save, camera aimed through the window toward the neighborhood (`~12.3k` draws). Hold 35–40 s, then quit. Within a run FPS holds to about ±0.3, against `6.6k–12.2k` draws between earlier Home runs.
- Compare only the steady windows: `--record` takes the whole session, loading and idle camera included. The default and water views sit at 30 fps (probably a cap), so they hide gains.

### MiniXS v2.2.1 merged, and compared with plain v2.2.1 (`tic-11fb`, 2026-12-14)
p1 at 300 W, 3440x1440, release builds, no card timers, the same launcher, settings and saves; each build with a cache of its own. Plain v2.2.1 got only what the bench needs (input script steps, run note) and the `shim.cpp` fix clang needs.

Balcony, native, full script, builds in turn (fps per run):

| Build | Runs | Mean | 1% low |
|---|---|---|---|
| v2.2.1 alone | 17.7 17.7 17.7 | 17.7 | 16 |
| ours before the merge | 38.2 38.5 38.8 38.0 38.2 | 38.3 | 35 |
| ours with v2.2.1 | 41.0 41.35 40.4 40.2 40.25 40.55 | 40.6 | 34 |

One run each while OBS recorded (x264 on the processor):

| Scene | Mode | v2.2.1 alone | ours with v2.2.1 |
|---|---|---|---|
| Balcony | native / quality / balanced | 17.2 / 17.0 / 17.0 | 40.3 / 47.4 / 46.7 |
| Street, walk | native / quality / balanced | 23.6 / 23.3 / 24.7 | 48.9 / 51.6 / 52.9 |

- v2.2.1 alone is limited by the processor here: the upscaler's mode changes nothing. Its own fast paths that are off on AMD or by default were left as they are. Other processors will show another gap.
- Ours stops gaining after quality at the balcony: the processor is the limit there as well, at about 47 fps.
- One GPU page fault in the street with the merge, the same kind as one before it: `tic-4804`.
- v2.2.1 keeps the caches under 8 and 4 GB and deletes the oldest files (`LARP_CACHE_PRUNE=0` stops it): going back and forth between builds translates shaders again.

### Depth of field and heat haze switches (`tic-f055`, 2026-12-14)
F10 → Picture → Screen effects: `depth_of_field` and `heat_haze` (`LARP_DEPTH_OF_FIELD`, `LARP_HEAT_HAZE`), both **off by default** at the user's request (`1`/`on` keeps the title's effect). Ported from VODKA v0.7.3 `emit/postfx.rs` (from Darner, GPL-3.0): the console programs are patched before translation, only where they have the exact shape looked for; a program with a shader replacement keeps the title's effect off by skipping the replacement.

- Balcony and street, p1, native, `fx-*` scripts: 12 depth-of-field programs and 6 heat-haze programs are changed, no errors, no GPU faults.
- One run each, effects on / off: balcony 39.6 / 40.65 fps, street 48.5 / 49.2 fps. Within the run-to-run spread; not a speed setting.
- In those views neither effect shows much: screenshots on and off look alike at full size. A scene that shows them (hot daytime road, aiming, cutscenes) is still to be compared.
- Changing either switch translates only the changed programs again at the next start; the `larp-shader` change itself translated the whole cache once.

### One card at native: driver wave sizes and translation bloat (`tic-8311`, 2026-12-14)
Balcony, native, p1 at 300 W, `--quick`, the mtest build (3283253).

| `RADV_PERFTEST` | fps, two runs |
|---|---|
| none | 40.8 / 40.1 |
| `pswave32` (pixel shaders in waves of 32) | 38.8 / 39.0 |
| `gewave32` (vertex, mesh work in waves of 32) | 39.8 / 39.6 |

- The driver's own wave sizes are fastest. Compute programs fix theirs (`WaveSize(64)`, the translator lowers for 64 lanes on AMD), so `cswave32` would change nothing. No errors or faults in any run.
- Translated against sent size, all 19,081 programs (`LARP_SHADER_SAVE`): median 3.3x, p90 4.9x. The heaviest 45 by card time (timers on) are 1.8-5x, except compute `6d7fe774` (7.6x, 0.33 ms) and `57724872` (5.7x, 0.16 ms). No outlier like the trees before `tic-ce22` (they are 3.9x now).
- `6d7fe774`: mostly index clamps (`UMin` on heap and buffer indices) and shifts around buffer loads. Worth little at 0.33 ms.
- The console's zero-preserving multiply comes out as `min(|a|,|b|) == 0 ? 0 : a*b` (six DXIL ops; 395 in compute `8bbcbda6`). Mesa 26.2's `nir_opt_algebraic` turns exactly that form into `fmulz` (`v_mul_dx9_zero_f32`), so the card very likely runs one instruction. Not checked in the ISA.
- With timers on, 8.8 of 22.4 ms on the graphics queue are between lists, of which 5.6 ms are the timers' own read-backs (as on 2026-12-12): not a lead.
- Next: the card's own view of a frame (Radeon GPU Profiler, `MESA_VK_TRACE=rgp`, supported by this RADV) for occupancy, stalls and the ISA of the heaviest programs. The download is in `~/.local/opt/rdts-dl/`, not unpacked.

### The card's code for one balcony frame: SGPR spills in 28% of pipelines (`tic-8311`, 2026-12-14)
`MESA_VK_TRACE=rgp` with a trigger file, balcony, native, p1. The trace hung p1 (RLC page fault, GPU reset succeeded, game ended with device removed; Mesa's advice is to force `profile_peak` first): the trace has no timing data, but its code object database holds the gfx1201 code of the 7,870 pipelines the run had made. Disassembled with `llvm-objdump --mcpu=gfx1201` (LLVM 22).

- The console's zero-preserving multiply does reach the card as one instruction: 1.85 million `v_mul_dx9_zero_f32` (plain and dual) in the code.
- **SGPR spills to VGPR lanes**: `v_writelane_b32 vN, sM, lane` / `v_readlane_b32` pairs on a few linear VGPRs (e.g. v92-v95, lanes 0-31), 1.24 / 1.31 million of them. Compute: 972 of 2,815 pipelines, 7.0% of their instructions; pixel: 1,209 of 4,074, 1.1%; geometry: 29 of 981. No pipeline uses scratch memory. Every pipeline reports 108 SGPRs (the allocation).
- 1.7 million `s_min_u32` (about 3% of all instructions): mostly the translator's heap index clamps (`Shader::heap_handle`, `VIEW_LIMIT`, 2047 for samplers) and buffer index clamps. They guard against indices read from memory the host has not got yet.
- Wave sizes in the code: 6,287 pipelines wave64, 1,583 wave32.
- Not known: which of these pipelines are the heavy ones (no timing; the trace's PSO correlation does not carry our program hashes) and what the spills cost on the card. Candidate causes, not tested: descriptors held in SGPRs (8 per image), the clamps, address arithmetic the console compiler kept in fewer registers.
- Next: a trace with timing (`RADV_PROFILE_PSTATE=profile_peak` or the sysfs level forced first), or per-program spill counts from a run that names its pipelines.

### Heavy programs: console registers against the card's (`tic-8311`, 2026-12-14)
The 44 heaviest programs by card time (timers on, balcony, native) matched to the trace's code objects by their 32-bit constants (DXIL from `LARP_SHADER_SAVE` against literals in the gfx1201 code), restricted to the same hardware stage and to code 0.5-5 times the console program's length (4-byte words / 6 bytes). Most heavy programs then have one clear match; host code is 1.1-3.3 times the console instructions. Console VGPRs and wave size from `NativeProgram`.

| program | ms | console | card |
|---|---|---|---|
| pixel 6539386a / 64ea0f34, foliage | 0.79 / 0.42 | w64, 35 VGPRs | w64, 48-60 |
| compute 8bbcbda6 | 0.58 | w32, 141 | w32, 144-168, 427 SGPR lane ops |
| compute f22a76fc, 940c2635, 2dc364df, 34fb51b8 | 0.38-0.58 | w32, 63-71 | w32, 96 |
| pixel 1cd9bc63, a9a0b814, tiled lighting | 0.34 / 0.27 | **w32**, 96 / 112 | **w64, 192** |
| pixel 4cde9067, 78a7a69c | 0.11 / 0.08 | **w32**, 128 / 112 | **w64, 192 / 252** |
| compute be6ce5d8 | 0.22 | w64, 72 | w64, 84-108, 798 SGPR lane ops |
| pixel 19acd330 | 0.13 | w64, 96 | w64, 144, 544 SGPR lane ops |

- The heavy programs keep the console's occupancy or near it: foliage at 48-60 VGPRs in wave64 still fits the most waves (assuming RDNA 3's 1,536 VGPRs per SIMD; not checked for RDNA 4). SGPR spills in the heavy ones come to some 0.1-0.3 ms a frame.
- The exception: pixel programs the console compiled for 32 lanes run as wave64 here with 192-252 VGPRs, about half the console's lanes in flight. Some 0.8 ms a frame; at most about 0.4 ms to gain. RADV picks one wave size for all pixel shaders (`pswave32` for all was slower, 38.9 against 40.5 fps); one per program needs a required subgroup size on fragment stages, not looked into.
- The title puts no work on its compute queues here (compute queue 0.00 ms, as in the 2026-12-12 baseline): its compute runs inside its graphics lists, so there is no async compute to give back. The second host queue is also of the direct type.
- Reading: the translated code is close to the console compiler's; the card's 22-24 ms is mostly the title's own work at 3440x1440. Left: overlap inside the graphics queue (the barriers as translated, `crate::barriers`), which needs a trace with timing.

### GPU traces with timing hang p1 on this stack (`tic-8311`, 2026-12-14)
`MESA_VK_TRACE=rgp` (Mesa 26.2.8, kernel 7.3.7, p1), balcony, native, three tries:

| settings | result |
|---|---|
| 512 MiB buffer, instruction timing on | RLC page fault (`ring:169 vmid:0`, client RLC), GPU reset, device removed; trace with code objects, no SQTT data |
| `RADV_PROFILE_PSTATE=profile_peak`, 256 MiB, no instruction timing | radv cancels the trace: "hang condition has been detected", asks for sysfs `profile_peak`; no fault |
| sysfs `power_dpm_force_performance_level=profile_peak`, 256 MiB, no instruction timing | the same RLC fault and reset as the first |

- So no timing from Radeon GPU Profiler on RDNA 4 here until a newer Mesa, kernel or firmware. Each fault leaves `dred-next-start` in the pipeline cache (removed by hand after the runs).
- The code objects of a faulting trace are still usable: see the two sections above.

### How much the draws' pixel shading costs: forced coarse shading (`tic-8311`, 2026-12-14)
`RADV_FORCE_VRS` does nothing on this card and driver (screenshot rows no more alike than without it, 40.6 / 40.0 fps). Branch `exp/shading-rate` (not in mtest) adds `LARP_FORCE_SHADING_RATE=1x2|2x1|2x2`: `RSSetShadingRate` at the start of every direct list, so each draw's pixel shader runs once per block. Compute passes (lighting, post-processing) are not touched. Balcony, native, `--quick`, one run each, recorded with OBS (AV1 on p2's VAAPI; `~/america/minixs-compare/shading-test/`).

| | fps | pixels equal to the one below / right |
|---|---|---|
| every pixel shaded | 40.3 | 7.9% / 8.5% |
| one run per 1x2 (every other row) | 42.4 (+5%) | 99.6% / 7.7% |
| one run per 2x2 | 43.2 (+7%) | 99.6% / 99.7% |

- Shading a quarter of the draws' pixels gives back about 1.7 ms of 24.8: the draws' pixel shaders are a modest share of the frame. Edges of thin things (stair rails, towel, shirt) step; flat walls look the same. No errors or faults.
- Quality mode (44% of all pixels, compute included) gives 47 fps, where the CPU is the limit (2026-12-14 comparison). So most of what pixels cost is in full-screen compute passes, not in the draws' shading, and the raster units' fill rate is not the limit here.

### Where one card's frame goes, pass by pass, native and quality (`tic-8311`, 2026-12-14)
`LARP_CARD_TIMES_ALL=<file>` (new) writes every kind of work of each timing report, not only the heaviest forty. Balcony, p1, `--quick`, timers on (31.6 fps native, 38.0 quality; without timers 40.3 and about 47). Four reports of 160 frames each, measured span only. Files: `~/.local/share/minixs/bench/ct-native.tsv`, `ct-quality.tsv`.

| ms a frame on the graphics queue | native | quality (44% of the pixels) |
|---|---|---|
| title's compute dispatches | 10.78 | 7.55 |
| title's draws | 8.78 | 6.82 |
| FSR (native AA / upscale) | 1.02 | 0.93 |
| ray-tracing structure builds | 0.75 | 0.73 |
| other layer work (uploads, depth twins, copies back) | 1.03 | 0.88 |
| **all work** | **22.36** | **16.93** |
| card idle between lists, without the timers' own read-backs | 3.67 | 3.76 |

- **No hot spot.** Half of the work is spread over 43 kinds of 1619. The heaviest are FSR at 1.02 ms and one foliage draw pipeline (`pixel 6539386a`) at 0.83 ms. Every other kind is below 0.6 ms.
- **Only about 9.7 ms scales with pixel count.** That is from a linear fit of native against quality. About 12.6 ms a frame does not change with resolution: shadow and depth passes, structure builds, FSR, uploads, and fixed-size compute passes (`6d7fe774`, `36f04a4e`, `fd465200`). So lowering resolution can reach about 50 fps on this card at best.
- **Correction to the section above:** quality mode is GPU-limited too, not CPU-limited. 16.9 ms of work plus 3.8 ms idle is 20.7 ms, which is the 47–48 fps it runs at.
- **The card idles about 3.7 ms a frame** (15%) with work already sent. These submissions were sent 28–38 ms ahead, so the CPU is not late.
  - 1.6 ms after the present's copy, once a frame.
  - 0.7 ms behind waits for the copy queue.
  - 0.5 ms between lists of one submission.
  - The rest is spread over about 13.6 submissions a frame.
  - This idle time is the biggest single item, ahead of any one pass.

### The same frame by stage, from the programs' own names (`tic-8311`, 2026-12-14)
Each shader container carries the title's program name (`…_Wrapped`, `cullfirst::program_name`). Keyword groups over the timings of the section above, ms a frame on p1, native / quality:

| stage | native | quality |
|---|---|---|
| geometry (objects, terrain, foliage, imposters into the G-buffer) | 5.48 | 4.23 |
| ray-traced GI and reflections (screen probes, final gather, ray binning, V-buffer rays) | 5.01 | 3.30 |
| the layer's own (FSR 1.02, structure builds 0.75, uploads, depth twins, list starts, copies back) | 2.80 | 2.56 |
| shadows (cascades, tiled shadow rendering) | 2.01 | 1.70 |
| lighting (tiled lighting, combined deferred, material masks) | 1.69 | 0.89 |
| post-processing | 1.20 | 0.90 |
| fog, sky, water, particles | 0.67 | 0.54 |
| culling and depth pyramid | 0.52 | 0.46 |
| long tail, none above 0.1 ms | 2.98 | 2.26 |

- The heaviest single kinds are prop foliage into the G-buffer: `MSNC_VS_PropFoliageSkinDeferred` and `MS_VS_PropFoliageDeferred`, both with `PS_PropFoliageDeferredTo_GBuffer`, 1.23 ms together. Next come the screen-probe ray tracing (`CS_ScreenProbes_TraceRays…` 0.58) and the gathers (`CS_Gather_Classified_2` 0.54, `CS_FinalGather_*` 0.86).
- `LARP_SKIP_PIPELINES` already drops every draw and dispatch of a pipeline with a named program, so whole groups such as prop foliage or skinned shadow casters can be left out to measure them. The culling chain is protected (`cullfirst.rs`).

### Dev console, groups of the title's work, card time by group (`tic-87ed`, `tic-cf3b`, 2026-12-14)
`~` opens a console in the bottom left (`larp-hle/src/devcon.rs`; `help` inside). Groups come from the programs' names (`larp-gpu/src/groups.rs`). Each group can be turned off, run once in N frames, or have its draws shaded at 1x2/2x1/2x2. `timing on` measures card time by group in one frame of 7, with marks only where the group changes. The F3 panel then shows each group's ms and state, with a two-minute line graph. Profiles are files of console commands (`<data>/profiles/<name>.txt`); `default` is written the first time the console runs anything. Bench scripts take `console <line>` steps.

Balcony, native, p1, one run each (`bench.sh --script …/devcon-test*.txt`):
- Group timing costs about 1 fps or less: 39.8–40.5 fps before, 39.5–41.0 after. Its timed frames total 21.6–23.0 ms, matching the full timing's 22.4 ms of work.
- By group, ms a timed frame: ray-traced light 5.3, ours 2.5–3.8 (FSR, structure builds, uploads), objects 2.0–3.0, lighting 2.1, shadows 2.0, foliage 1.2–1.9, people 1.4–2.2, post 1.3, other 1.7–2.9, decals 0.5, culling 0.5, far stand-ins 0.45.
- Foliage off: 38.7 to 43.2 fps, trees bare. Foliage at 2x2: 41.2. Shadows off: about 43.5.
- Ray-traced light once in 2 frames: not measured cleanly. The idle camera turned toward the water mid-step, which halved the draws.
