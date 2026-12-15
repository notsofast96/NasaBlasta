//! Two cards drawing the frames in turn (tic-bec0, with `linux/twin/twin.c`):
//! both run the same lists, and the title's draws and dispatches on the
//! graphics queue are predicated on a value each card has its own of.
//! Copies, fills, builds and everything of the layer's own run on both.
//!
//! `LARP_TURN_FILE` names the file the value's GPU address is written to,
//! in hex; the library writes the value (not zero: skip) between frames.
//! The file of that name with `.skip` behind it holds how much of it is
//! skipped, a [`What`]'s number and the fewest groups of a surface dispatch
//! to skip, and may change during the run.

use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use windows::Win32::Graphics::Direct3D12::*;

use crate::host::HostList;

/// The value's buffer, zero until the library writes it.
fn value() -> Option<&'static ID3D12Resource> {
    static VALUE: OnceLock<Option<ID3D12Resource>> = OnceLock::new();
    VALUE
        .get_or_init(|| {
            let file = std::env::var("LARP_TURN_FILE").ok().filter(|f| !f.is_empty())?;
            let heap = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 65536,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let mut made: Option<ID3D12Resource> = None;
            // SAFETY: plain object creation; the structures outlive the call.
            unsafe {
                crate::host::host()?
                    .device
                    .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut made)
                    .ok()?;
            }
            let made = made?;
            // SAFETY: a live buffer.
            let at = unsafe { made.GetGPUVirtualAddress() };
            let written = std::fs::write(&file, format!("{at:x}\n"));
            tracing::info!(at = format_args!("{at:#x}"), ok = written.is_ok(), "frames in turn: the title's draws are predicated");
            written.ok().map(|()| made)
        })
        .as_ref()
}

/// What a list records next; each is skipped from its number on.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(crate) enum What {
    Draw = 1,
    /// A dispatch over a surface (more than one row of groups).
    Surface = 2,
    /// A dispatch whose size the card decides.
    Indirect = 3,
    /// A dispatch in one dimension: it may bring the scene's data up to
    /// date, and a card that skips one has it wrong from then on.
    Line = 4,
    /// The layer's own, or a build: never.
    Ours = 255,
}

/// Changes of predication since the last look at the file.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How much is skipped now, and the fewest groups of a surface dispatch:
/// read again each half second.
fn skipped() -> (u32, u32) {
    use std::sync::atomic::{AtomicU32, AtomicU64};
    static NOW: AtomicU32 = AtomicU32::new(1);
    static GROUPS: AtomicU32 = AtomicU32::new(0);
    static READ: AtomicU64 = AtomicU64::new(0);
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    let at = START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 / 500 + 1;
    if READ.swap(at, Ordering::Relaxed) != at
        && let Ok(file) = std::env::var("LARP_TURN_FILE")
        && let Ok(text) = std::fs::read_to_string(file + ".skip")
    {
        let mut words = text.split_whitespace().map(|w| w.parse().unwrap_or(0));
        let (what, groups) = (words.next().unwrap_or(1), words.next().unwrap_or(0));
        let changes = CHANGES.swap(0, Ordering::Relaxed);
        let other = NOW.swap(what, Ordering::Relaxed) != what;
        if GROUPS.swap(groups, Ordering::Relaxed) != groups || other || at.is_multiple_of(8) {
            tracing::info!(what, groups, changes, "frames in turn: what is skipped, and the changes of predication in the last half second");
        }
    }
    (NOW.load(Ordering::Relaxed), GROUPS.load(Ordering::Relaxed))
}

/// `list` records a `what` next.
pub(crate) fn next(list: &HostList, what: What) {
    next_of(list, what, u32::MAX);
}

/// [`next`] for a dispatch of `groups` groups.
pub(crate) fn next_of(list: &HostList, what: What, groups: u32) {
    if value().is_none() {
        return;
    }
    let title = what != What::Ours
        && {
            let (most, fewest) = skipped();
            what as u32 <= most && groups >= fewest
        }
        && list.turns.graphics.load(Ordering::Relaxed);
    if list.turns.predicated.load(Ordering::Relaxed) == title {
        return;
    }
    let Some(value) = value() else { return };
    list.turns.predicated.store(title, Ordering::Relaxed);
    CHANGES.fetch_add(1, Ordering::Relaxed);
    // SAFETY: an open list; the buffer lives as long as the process.
    unsafe {
        list.list.SetPredication(title.then_some(value), 0, D3D12_PREDICATION_OP_NOT_EQUAL_ZERO);
    }
}

/// A host list's part in it.
#[derive(Default)]
pub(crate) struct Turns {
    /// It records a graphics list of the title's.
    pub(crate) graphics: std::sync::atomic::AtomicBool,
    predicated: std::sync::atomic::AtomicBool,
}

impl Turns {
    /// The list was opened.
    pub(crate) fn opened(&self) {
        self.predicated.store(false, Ordering::Relaxed);
    }
}
