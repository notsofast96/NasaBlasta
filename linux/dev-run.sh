#!/usr/bin/env bash
# Fast build-and-run dev wrapper for MiniXS on a multi-GPU RDNA 4 workstation.
#
# GPUs go by the names given in MINIXS_GPU_SERIALS (e.g. p1, p2, monitor) and are found
# by ASIC serial: PCI addresses and cardN numbers change between boots.
#
# Usage:
#   ./linux/dev-run.sh [options] [-- extra run.sh / MiniXS args...]
#
# Options:
#   --build              Build MiniXS.exe first (dev-fast profile unless --release/--diag)
#   --release            Use release profile (ThinLTO — use for real perf measurements!)
#   --diag               Use dev-fast + diagnostics feature (or --release --diag for diag)
#   --profile-gpu        Enable LARP_CARD_TIMES=1 (per-pass GPU timestamps + queue bubbles)
#                        and log per-GPU sysfs utilization to ~/.local/share/minixs/sys-telemetry.jsonl
#   --no-skip-intro      Do not skip the startup intro video (LARP_SKIP_INTRO=1 is on by default)
#   --no-perf-overlay    Start with detailed F9 perf overlay hidden (LARP_PERF_OVERLAY=1 is on by default)
#   --gpus <cards>       The GPUs the game uses (default: p1): names separated by commas
#                        (names from MINIXS_GPU_SERIALS, e.g. p1,p2), `all`, or an older preset:
#                          headless = p1, headless2 = p2, dual-headless = p1,p2,
#                          dual-monitor = p1,monitor
#   --print-env          Forward --print-env to linux/run.sh (no launch)
#   --dry-run            Forward --dry-run to linux/run.sh (no --execute)
#   -h, --help           Show help
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
GAME="${GAME:-}"  # empty: run.sh uses LARP_GAME_EXE from linux.env

DO_BUILD=0
PROFILE="dev-fast"
DIAG=0
PROFILE_GPU=0
SKIP_INTRO="${LARP_SKIP_INTRO:-1}"
PERF_OVERLAY="${LARP_PERF_OVERLAY:-1}"
GPU_PRESET="p1"
EXTRA_ARGS=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --build)
      DO_BUILD=1
      shift
      ;;
    --release)
      PROFILE="release"
      shift
      ;;
    --diag)
      DIAG=1
      shift
      ;;
    --profile-gpu)
      PROFILE_GPU=1
      shift
      ;;
    --no-skip-intro)
      SKIP_INTRO=0
      shift
      ;;
    --no-perf-overlay)
      PERF_OVERLAY=0
      shift
      ;;
    --gpus)
      GPU_PRESET="${2:?--gpus requires a preset}"
      shift 2
      ;;
    --print-env|--dry-run|--no-tail)
      EXTRA_ARGS+=("$1")
      shift
      ;;
    -h|--help)
      sed -n '2,32p' "$0"
      exit 0
      ;;
    --)
      shift
      EXTRA_ARGS+=("$@")
      break
      ;;
    *)
      EXTRA_ARGS+=("$1")
      shift
      ;;
  esac
done

if [[ "$DO_BUILD" -eq 1 ]]; then
  build_flags=()
  if [[ "$PROFILE" == "release" && "$DIAG" -eq 1 ]]; then
    PROFILE="diag"
    build_flags+=(--diag)
  elif [[ "$PROFILE" == "release" ]]; then
    build_flags+=(--release)
  elif [[ "$DIAG" -eq 1 ]]; then
    build_flags+=(--fast-diag)
  else
    build_flags+=(--fast)
  fi
  "$SCRIPT_DIR/build.sh" "${build_flags[@]}"
fi

export LARP_LINUX_CONFIG="${LARP_LINUX_CONFIG:-$HOME/.config/minixs/linux.env}"
export LARP_SKIP_INTRO="$SKIP_INTRO"
export LARP_PERF_OVERLAY="$PERF_OVERLAY"
export LARP_RADV_TRANSFER_QUEUE="${LARP_RADV_TRANSFER_QUEUE:-1}"
if [[ -z "${LARP_CONTROLS_INI:-}" && -f "$SCRIPT_DIR/../controls.ini" ]]; then
  export LARP_CONTROLS_INI="Z:$(cd "$SCRIPT_DIR/.." && pwd -P)/controls.ini"
  LARP_CONTROLS_INI="${LARP_CONTROLS_INI//\//\\}"
fi

TELEMETRY_PID=""
cleanup_telemetry() {
  if [[ -n "$TELEMETRY_PID" ]]; then
    kill "$TELEMETRY_PID" 2>/dev/null || true
    wait "$TELEMETRY_PID" 2>/dev/null || true
  fi
}

# Name to ASIC serial (/sys/bus/pci/devices/*/unique_id), then to the PCI
# address the card has now. From MINIXS_GPU_SERIALS in the environment or
# linux.env: "p1=<serial> p2=<serial> ...".
declare -A GPU_SERIAL=()
serials="${MINIXS_GPU_SERIALS:-$(sed -n 's/^MINIXS_GPU_SERIALS="\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' "$LARP_LINUX_CONFIG" 2>/dev/null | tail -1)}"
for pair in $serials; do GPU_SERIAL[${pair%%=*}]="${pair#*=}"; done
declare -A GPU_AT=()
for id in /sys/bus/pci/devices/*/unique_id; do
  for name in "${!GPU_SERIAL[@]}"; do
    if [[ "$(cat "$id" 2>/dev/null)" == "${GPU_SERIAL[$name]}" ]]; then
      GPU_AT[$name]="$(basename "$(dirname "$id")")"
    fi
  done
done
GPU_PCI=""
for name in "${!GPU_AT[@]}"; do GPU_PCI+="$name=${GPU_AT[$name]} "; done
export GPU_PCI

if [[ "$PROFILE_GPU" -eq 1 ]]; then
  export LARP_CARD_TIMES=1
  export TELEMETRY_OUT="${LARP_TELEMETRY_LOG:-$HOME/.local/share/minixs/sys-telemetry.jsonl}"
  mkdir -p "$(dirname "$TELEMETRY_OUT")"
  : > "$TELEMETRY_OUT"
  trap cleanup_telemetry EXIT
  python3 -u -c '
import json, os, time
out = open(os.environ["TELEMETRY_OUT"], "a", buffering=1)
cards = dict(c.split("=") for c in os.environ["GPU_PCI"].split())
def rd(p):
    try:
        return int(open(p).read().strip())
    except Exception:
        return None
while True:
    row = {"t": round(time.time(), 2), "gpus": {}}
    for name, pci in cards.items():
        base = f"/sys/bus/pci/devices/{pci}"
        row["gpus"][f"{name} {pci[5:]}"] = {
            "busy": rd(f"{base}/gpu_busy_percent"),
            "mem_busy": rd(f"{base}/mem_busy_percent"),
            "vram_mb": (v // (1024 * 1024)) if (v := rd(f"{base}/mem_info_vram_used")) is not None else None,
        }
    out.write(json.dumps(row) + "\n")
    time.sleep(0.5)
' &
  TELEMETRY_PID=$!
  printf 'Profiling active: LARP_CARD_TIMES=1 + sysfs GPU telemetry -> %s\n' "$TELEMETRY_OUT" >&2
fi

RUN_CMD=("$SCRIPT_DIR/run.sh" --profile "$PROFILE" ${GAME:+"$GAME"} "${EXTRA_ARGS[@]}")

run_scoped() {
  if [[ "$PROFILE_GPU" -eq 1 ]]; then
    "$@"
  else
    exec "$@"
  fi
}

# Runs the game on the named GPUs.
run_on_gpus() {
  local name pci kind node allow=() shown=()
  for name in "$@"; do
    pci="${GPU_AT[$name]:-}"
    if [[ -z "$pci" ]]; then
      printf 'error: GPU "%s" not found (names: %s all; set MINIXS_GPU_SERIALS)\n' "$name" "${!GPU_SERIAL[*]}" >&2
      exit 1
    fi
    for kind in card render; do
      node="$(readlink -e "/dev/dri/by-path/pci-$pci-$kind")"
      allow+=(-p "DeviceAllow=$node rw")
    done
    shown+=("$name ($pci)")
  done
  if [[ $# -eq 1 ]]; then
    export DRI_PRIME="pci-${pci//[:.]/_}!"
  fi
  printf 'GPUs: %s\n' "${shown[*]}" >&2
  run_scoped systemd-run --user --scope \
    -p DevicePolicy=closed \
    "${allow[@]}" \
    -p 'DeviceAllow=/dev/input/* rw' \
    -p 'DeviceAllow=/dev/snd/* rw' \
    -p 'DeviceAllow=/dev/uinput rw' \
    -p 'DeviceAllow=/dev/uhid rw' \
    -p 'DeviceAllow=/dev/hidraw* rw' \
    "${RUN_CMD[@]}"
}

case "$GPU_PRESET" in
  headless)      GPU_PRESET=p1 ;;
  headless2)     GPU_PRESET=p2 ;;
  dual-headless) GPU_PRESET=p1,p2 ;;
  dual-monitor)  GPU_PRESET=p1,monitor ;;
esac
if [[ "$GPU_PRESET" == all ]]; then
  run_scoped "${RUN_CMD[@]}"
else
  IFS=, read -ra names <<< "$GPU_PRESET"
  run_on_gpus "${names[@]}"
fi
