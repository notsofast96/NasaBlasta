#!/usr/bin/env bash
# Unattended benchmark run: loads the game from a frozen copy of the save,
# plays an input script, measures, quits and analyzes. See linux/bench/*.txt.
#
# Usage:
#   env LARP_FOO=1 ./linux/bench.sh [options] <label>
#
# Options:
#   --script FILE   Input script (default: linux/bench/neighborhood.txt)
#   --quick         linux/bench/quick.txt: 1.5 min a run, 15 s of it measured
#   --set KEY=VALUE A setting for this run alone (repeatable), e.g.
#                   --set upscaler_mode=performance, where the CPU is the limit
#   --save NAME     Frozen save to start from (default: home). Copied from the
#                   real save the first time it is named, never written again.
#   --note TEXT     Shown at the top of the picture during the run (default:
#                   the label)
#   --timeout S     Stop the run after this many seconds (default: 420)
#   --gpus CARDS    as dev-run.sh takes them (default: p1)
#   --profile P     release or dev-fast (default: release)
#   --no-card-times Leave the GPU pass timers off (truer frame rate)
#   --record        Append the result to research/perf-history.jsonl
#   --ticket ID     Ticket for --record
#   --notes TEXT    Notes for --record
#
# Results: ~/.local/share/minixs/bench/runs/<time>-<label>/
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
BASE="$HOME/.local/share/minixs"
BENCH="$BASE/bench"
SCRIPT="$SCRIPT_DIR/bench/neighborhood.txt"
SAVE="home"
TIMEOUT=420
GPUS="p1"
PROFILE="release"
CARD_TIMES=1
LABEL=""
NOTE="${LARP_RUN_NOTE:-}"
RECORD=()
SETTINGS=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --script) SCRIPT="$(realpath "${2:?}")"; shift 2 ;;
    --quick) SCRIPT="$SCRIPT_DIR/bench/quick.txt"; shift ;;
    --set) [[ "${2:?}" =~ ^[a-z_0-9]+=.+$ ]] || { printf 'error: --set wants KEY=VALUE\n' >&2; exit 2; }
      SETTINGS+=("$2"); shift 2 ;;
    --save) SAVE="${2:?}"; shift 2 ;;
    --note) NOTE="${2:?}"; shift 2 ;;
    --timeout) TIMEOUT="${2:?}"; shift 2 ;;
    --gpus) GPUS="${2:?}"; shift 2 ;;
    --profile) PROFILE="${2:?}"; shift 2 ;;
    --no-card-times) CARD_TIMES=0; shift ;;
    --record) RECORD+=(--record); shift ;;
    --ticket) RECORD+=(--ticket "${2:?}"); shift 2 ;;
    --notes) RECORD+=(--notes "${2:?}"); shift 2 ;;
    -h|--help) sed -n '2,27p' "$0"; exit 0 ;;
    -*) printf 'error: unknown option %s\n' "$1" >&2; exit 2 ;;
    *) LABEL="$1"; shift ;;
  esac
done
[[ "$LABEL" =~ ^[A-Za-z0-9._-]+$ ]] || { printf 'error: a label of letters, digits, . _ - is required\n' >&2; exit 2; }
[[ "$SAVE" =~ ^[A-Za-z0-9._-]+$ ]] || { printf 'error: bad save name %s\n' "$SAVE" >&2; exit 2; }
[[ -f "$SCRIPT" ]] || { printf 'error: no input script %s\n' "$SCRIPT" >&2; exit 2; }
# (The process is named after the game's main thread: matched by its program.)
if pgrep -f '^[A-Z]:.*(MiniXS|larp)\.exe' >/dev/null; then
  printf 'error: the game is already running\n' >&2
  exit 1
fi

wine_path() { local p="Z:$1"; printf '%s' "${p//\//\\}"; }

FROZEN="$BENCH/saves/$SAVE"
if [[ ! -d "$FROZEN" ]]; then
  mkdir -p "$BENCH/saves"
  cp -a "$BASE/data" "$FROZEN.part"
  mv "$FROZEN.part" "$FROZEN"
  printf 'Froze the current save as "%s"\n' "$SAVE"
fi
OUT="$BENCH/runs/$(date +%Y%m%d-%H%M%S)-$LABEL"
mkdir -p "$OUT/shots"
cp -a "$FROZEN" "$OUT/data"
cp "$SCRIPT" "$OUT/script.txt"
for s in "${SETTINGS[@]}"; do
  ini="$(find "$OUT/data" -name settings.ini | head -1)"
  [[ -n "$ini" ]] && grep -qE "^${s%%=*} *=" "$ini" || { printf 'error: no setting %s in the save\n' "${s%%=*}" >&2; exit 2; }
  KEY="${s%%=*}" VALUE="${s#*=}" perl -pi -e 's/^(\Q$ENV{KEY}\E\s*=\s*).*?(\r?)$/$1$ENV{VALUE}$2/' "$ini"
done
printf '%s\n' "${SETTINGS[@]}" > "$OUT/settings.txt"
env | grep -E '^(LARP|VKD3D|RADV|PROTON|MESA)_' | sort > "$OUT/env.txt" || true

export LARP_RUN_NOTE="${NOTE:-$LABEL}"
export LARP_DATA_DIR; LARP_DATA_DIR="$(wine_path "$OUT/data")"
export LARP_INPUT_SCRIPT; LARP_INPUT_SCRIPT="$(wine_path "$OUT/script.txt")"
export LARP_SCREENSHOT_DIR; LARP_SCREENSHOT_DIR="$(wine_path "$OUT/shots")"
export LARP_LINUX_LOG="$OUT/play.log"
export LARP_TELEMETRY_LOG="$OUT/sys-telemetry.jsonl"
export LARP_DISPLAY_MODE="${LARP_DISPLAY_MODE:-borderless}"
export LARP_CONTROLS="${LARP_CONTROLS:-pad}"

FLAGS=(--gpus "$GPUS" --no-tail)
[[ "$PROFILE" == release ]] && FLAGS+=(--release)
[[ "$CARD_TIMES" -eq 1 ]] && FLAGS+=(--profile-gpu)

"$SCRIPT_DIR/dev-run.sh" "${FLAGS[@]}" >"$OUT/launch.log" 2>&1 &
RUN_PID=$!

# The scope dev-run.sh puts the game in.
run_scope() {
  local pid
  for pid in "$RUN_PID" $(pgrep -P "$RUN_PID"); do
    sed -n 's|.*/\(run-[^/]*\.scope\)$|\1|p' "/proc/$pid/cgroup" 2>/dev/null
  done | head -1
}
stop_run() {
  local scope
  scope="$(run_scope)"
  [[ -z "$scope" ]] || systemctl --user stop "$scope" || true
  kill "$RUN_PID" 2>/dev/null || true
}
trap 'stop_run' INT TERM

STATUS=ok
START=$SECONDS
while kill -0 "$RUN_PID" 2>/dev/null; do
  if (( SECONDS - START > TIMEOUT )); then
    STATUS=timeout
    stop_run
    break
  fi
  sleep 1
done
wait "$RUN_PID" || true

grep -aE 'input script: ' "$OUT/play.log" | cut -c12-19,28-200 || true
if [[ "$STATUS" == ok ]] && ! grep -aq 'input script: .*: quit' "$OUT/play.log"; then
  STATUS="ended before the script did"
fi
printf 'Run %s: %s\n' "$STATUS" "$OUT"
[[ "$STATUS" == ok ]] || exit 1
if [[ ${#RECORD[@]} -gt 0 && "${RECORD[*]}" == *--record* ]]; then
  ARGS=()
  for a in "${RECORD[@]}"; do ARGS+=("$a"); [[ "$a" == --record ]] && ARGS+=("$LABEL"); done
  RECORD=("${ARGS[@]}")
fi
"$SCRIPT_DIR/analyze-profile.py" --log "$OUT/play.log" --sys "$OUT/sys-telemetry.jsonl" "${RECORD[@]}" | tee "$OUT/report.txt"
