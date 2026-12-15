//! Environment-variable feature flags for experimental post-`v1.1.2` GPU
//! CPU-overhead fast paths.
//!
//! Verified flags
//! (`LARP_FAST_HEAP_TABLES`, `LARP_OPT_VIEW_MIRROR`, `LARP_OPT_LIST_REUSE`,
//! `LARP_OPT_RELEASE_HELD`, `LARP_OPT_SKIP_UNTOUCHED_LISTS`,
//! `LARP_OPT_FENCE_WAIT`, `LARP_OPT_COPY_BATCH`) default to **ON** (`=0`/`off`/`false` to disable
//! for A/B testing without rebuilding):
//! - `LARP_FAST_HEAP_TABLES`: early `(list.id(), heaps)` cache check in
//!   `draw::State::heap_buffers` and `view_shifts`.
//! - `LARP_OPT_COPY_BATCH`: defaults **ON** (`0` to disable); unified `small_and_heap_send` + sorted/coalesced
//!   copy runs + `COPY_DEST` global enhanced barrier.
//! - `LARP_HEAP_SCATTER`: small writes of the fed graphics heap as one parcel.
//! - `LARP_OPT_VIEW_MIRROR`: descriptor `null_kind` skip, `strides_held`
//!   shadowing, and lock-free `is_buffer` bitset.
//! - `LARP_OPT_LIST_REUSE`: skip `HostList::clear()` on clean reset, guard
//!   empty `own_back()`, and batch `SPARE_STATES`/`IDLE` locks.
//! - `LARP_OPT_RELEASE_HELD`: non-blocking `try_lock` + `RECHECK` handoff in
//!   `queue::release_held` and bounded `larp-reaper` COM drop thread.
//! - `LARP_OPT_SKIP_UNTOUCHED_LISTS`: defaults **ON** (`0`/`off`/`false` to
//!   disable); skip submitting untouched empty title command lists to
//!   `ExecuteCommandLists`.

use std::sync::OnceLock;

#[inline]
pub(crate) fn parse_opt_in_flag(value: Option<&std::ffi::OsStr>) -> bool {
    let Some(raw) = value.and_then(|v| v.to_str()) else {
        return false;
    };
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "on" | "true" | "yes"
    )
}

#[inline]
pub(crate) fn parse_default_on_flag(value: Option<&std::ffi::OsStr>) -> bool {
    let Some(raw) = value.and_then(|v| v.to_str()) else {
        return true;
    };
    !matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "off" | "false" | "no"
    )
}

#[inline]
fn env_bool_default_on(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = parse_default_on_flag(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// Default ON (`LARP_FAST_HEAP_TABLES=0|off|false` to disable): early
/// `(list.id(), heaps)` cache check in `draw::State::heap_buffers` and
/// `view_shifts`.
#[inline]
pub(crate) fn fast_heap_tables() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_FAST_HEAP_TABLES", "fast heap table cache")
}

/// Unified copy-upload batching and coalescing with `COPY_DEST` enhanced
/// barrier. Default: ON (`LARP_OPT_COPY_BATCH=0` to disable, tic-8364).
#[inline]
pub(crate) fn opt_copy_batch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_OPT_COPY_BATCH", "copy-upload batching & coalescing")
}

/// Small writes of the fed graphics heap go up as one parcel a shader
/// unpacks. Default: ON (`LARP_HEAP_SCATTER=0` to disable, tic-1c91).
pub(crate) fn heap_scatter() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_HEAP_SCATTER", "small heap writes unpacked by a shader")
}

/// The title's job threads and those that record and translate stay on cores
/// of their own. Default: ON (`LARP_PIN_THREADS=0` to disable, tic-786e).
pub(crate) fn pin_threads() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_PIN_THREADS", "threads kept on cores of their own")
}

/// Default ON (`LARP_OPT_VIEW_MIRROR=0|off|false` to disable): descriptor
/// `null_kind` skip, WC `strides_held` shadowing, and `is_buffer` bitset.
#[inline]
pub(crate) fn opt_view_mirror() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_OPT_VIEW_MIRROR", "descriptor view mirror fast path")
}

/// Default ON (`LARP_OPT_LIST_REUSE=0|off|false` to disable): command-list
/// reset/recycle fast path.
#[inline]
pub(crate) fn opt_list_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_OPT_LIST_REUSE", "command-list reset/recycle fast path")
}

/// Default ON (`LARP_OPT_RELEASE_HELD=0|off|false` to disable): non-blocking
/// `release_held` + bounded `larp-reaper` COM drop thread.
#[inline]
pub(crate) fn opt_release_held() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(
        &ON,
        "LARP_OPT_RELEASE_HELD",
        "non-blocking release_held + bounded COM reaper",
    )
}

/// Default ON (`LARP_OPT_FENCE_WAIT=0|off|false` to disable):
/// detour the title's busy-wait fence wait (`+0x4FB0AD0`) to a short spin
/// followed by `WaitOnAddress`, woken by `WakeByAddressAll` in `fence::set`.
#[inline]
pub fn opt_fence_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(&ON, "LARP_OPT_FENCE_WAIT", "title fence wait")
}

/// Default ON (`LARP_OPT_SKIP_UNTOUCHED_LISTS=0|off|false` to disable):
/// skip submitting untouched empty title command lists to
/// `ExecuteCommandLists`. Default: ON.
#[inline]
pub(crate) fn opt_skip_untouched_lists() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool_default_on(
        &ON,
        "LARP_OPT_SKIP_UNTOUCHED_LISTS",
        "skip submitting untouched title command lists",
    )
}

const DEFAULT_INLINE_COPY_KB: u64 = 512;

fn parse_inline_copy_bytes(value: Option<&std::ffi::OsStr>) -> u64 {
    let Some(raw) = value.and_then(|v| v.to_str()) else {
        return 0;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if matches!(trimmed.to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no") {
        return 0;
    }
    if matches!(trimmed.to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes") {
        return DEFAULT_INLINE_COPY_KB << 10;
    }
    trimmed
        .parse::<u64>()
        .map_or(DEFAULT_INLINE_COPY_KB << 10, |kb| kb.saturating_mul(1024))
}

/// Opt-in byte cap for inlining non-readback buffer uploads on `GRAPHICS` (tic-f777).
/// `LARP_INLINE_SMALL_COPIES`: unset/`0`/`off` = disabled, `1`/`on` = 512 KiB, `<N>` = N KiB.
#[inline]
pub(crate) fn inline_copy_max_bytes() -> u64 {
    static MAX_BYTES: OnceLock<u64> = OnceLock::new();
    *MAX_BYTES.get_or_init(|| {
        let bytes = parse_inline_copy_bytes(std::env::var_os("LARP_INLINE_SMALL_COPIES").as_deref());
        tracing::info!(
            on = bytes > 0,
            max_kb = bytes >> 10,
            "perf: inline small buffer copies on graphics queue (LARP_INLINE_SMALL_COPIES)"
        );
        bytes
    })
}

#[inline]
pub(crate) fn inline_small_copies() -> bool {
    inline_copy_max_bytes() > 0
}

#[cfg(test)]
mod tests {
    use super::{parse_default_on_flag, parse_inline_copy_bytes, parse_opt_in_flag};
    use std::ffi::OsStr;

    #[test]
    fn experimental_fast_paths_default_off_unless_explicitly_opted_in() {
        assert!(!parse_opt_in_flag(None));
        assert!(!parse_opt_in_flag(Some(OsStr::new(""))));
        assert!(!parse_opt_in_flag(Some(OsStr::new("0"))));
        assert!(!parse_opt_in_flag(Some(OsStr::new("off"))));
        assert!(!parse_opt_in_flag(Some(OsStr::new("false"))));
        assert!(parse_opt_in_flag(Some(OsStr::new("1"))));
        assert!(parse_opt_in_flag(Some(OsStr::new("on"))));
        assert!(parse_opt_in_flag(Some(OsStr::new("TRUE"))));
        assert!(parse_opt_in_flag(Some(OsStr::new(" yes "))));
    }

    #[test]
    fn skip_untouched_lists_defaults_on_unless_explicitly_disabled() {
        assert!(parse_default_on_flag(None));
        assert!(parse_default_on_flag(Some(OsStr::new(""))));
        assert!(parse_default_on_flag(Some(OsStr::new("1"))));
        assert!(parse_default_on_flag(Some(OsStr::new("on"))));
        assert!(parse_default_on_flag(Some(OsStr::new("true"))));
        assert!(!parse_default_on_flag(Some(OsStr::new("0"))));
        assert!(!parse_default_on_flag(Some(OsStr::new(" 0 "))));
        assert!(!parse_default_on_flag(Some(OsStr::new("off"))));
        assert!(!parse_default_on_flag(Some(OsStr::new("OFF"))));
        assert!(!parse_default_on_flag(Some(OsStr::new("false"))));
        assert!(!parse_default_on_flag(Some(OsStr::new("False"))));
        assert!(!parse_default_on_flag(Some(OsStr::new("no"))));
    }

    #[test]
    fn inline_copy_bytes_parses_off_on_and_custom_kb() {
        assert_eq!(parse_inline_copy_bytes(None), 0);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new(""))), 0);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new("1"))), 512 << 10);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new("on"))), 512 << 10);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new("0"))), 0);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new("off"))), 0);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new("false"))), 0);
        assert_eq!(parse_inline_copy_bytes(Some(OsStr::new("1024"))), 1024 << 10);
    }
}
