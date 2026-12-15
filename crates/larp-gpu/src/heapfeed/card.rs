//! With the feed's check (`LARP_HEAP_CHECK=1`): which bytes of the fed heap
//! the card itself has written. Every two seconds the card buffer is read
//! back behind a send and held against the feed's model, which is all that
//! was sent to it: what differs, the card wrote (tic-1c91).

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::{Feed, Region};

const EVERY: Duration = Duration::from_secs(2);
const GRAIN: usize = 256;

struct Card {
    last: Option<Instant>,
    /// What this send leaves in the card buffer but for the card's writes,
    /// and where the heap begins.
    sent: Option<(Vec<u8>, usize)>,
    own: Vec<(usize, usize)>,
    regions: Vec<Region>,
    buffer: Option<ID3D12Resource>,
    /// Grains found written outside the card's own ranges, by offset, and
    /// in how many looks.
    found: BTreeMap<usize, u32>,
    looks: u32,
}

static CARD: Mutex<Card> = Mutex::new(Card {
    last: None,
    sent: None,
    own: Vec::new(),
    regions: Vec::new(),
    buffer: None,
    found: BTreeMap::new(),
    looks: 0,
});

/// A submission takes what `feed` queued, all its model holds.
pub(super) fn sent(feed: &Feed) {
    let (Some(model), Some(heap)) = (&feed.model, &feed.heap) else { return };
    let mut card = CARD.lock().unwrap_or_else(|e| e.into_inner());
    if feed.cards_own.is_empty() || card.last.is_some_and(|t| t.elapsed() < EVERY) {
        return;
    }
    card.last = Some(Instant::now());
    card.sent = Some((model.clone(), heap.start));
    card.own.clone_from(&feed.cards_own);
    card.regions.clone_from(&feed.regions);
}

/// Behind that submission's copies, under the submission lock.
pub(super) fn check(host: &crate::host::Host, buffer: &ID3D12Resource) {
    let mut card = CARD.lock().unwrap_or_else(|e| e.into_inner());
    let Some((sent, start)) = card.sent.take() else { return };
    let len = sent.len() as u64;
    if card.buffer.is_none() {
        card.buffer = host.read_back_buffer(crate::hostmem::Pool::Diagnostics, len);
    }
    let Some(back) = card.buffer.clone() else { return };
    super::scatter::finish();
    if let Err(e) = host.fetch_behind_copies(buffer, &back, len) {
        tracing::warn!("the fed graphics heap's card buffer could not be read back ({e})");
        return;
    }
    let mut data = std::ptr::null_mut();
    // SAFETY: a read-back buffer of `len` bytes, filled.
    if unsafe { back.Map(0, None, Some(&mut data)) }.is_err() {
        return;
    }
    // SAFETY: as above, mapped until the unmap below.
    let now = unsafe { std::slice::from_raw_parts(data as *const u8, len as usize) };
    let (mut own, mut other) = (0u64, 0u64);
    let mut by_part: BTreeMap<&'static str, (u64, usize)> = BTreeMap::new();
    for (g, (a, b)) in now.chunks(GRAIN).zip(sent.chunks(GRAIN)).enumerate() {
        if a == b {
            continue;
        }
        let at = start + g * GRAIN;
        if card.own.iter().any(|r| r.0 < at + GRAIN && at < r.1) {
            own += 1;
            continue;
        }
        other += 1;
        *card.found.entry(g * GRAIN).or_insert(0) += 1;
        let name = card.regions.iter().find(|r| (r.from..r.to).contains(&at)).map_or("elsewhere", |r| r.name);
        by_part.entry(name).or_insert((0, at)).0 += 1;
    }
    // SAFETY: mapped above.
    unsafe { back.Unmap(0, None) };
    card.looks += 1;
    let runs = card.found.keys().zip(card.found.keys().skip(1)).filter(|(a, b)| *a + GRAIN != **b).count()
        + usize::from(!card.found.is_empty());
    tracing::info!(
        "the fed graphics heap as the card has it, look {}: of {} grains of {GRAIN} bytes {own} differ from what was \
         sent in the card's own ranges, {other} outside: {}; so far {} outside, in {runs} runs, the first at {:x?}",
        card.looks,
        sent.len() / GRAIN,
        by_part.iter().map(|(n, (c, at))| format!("{n} {c} (first {at:#x})")).collect::<Vec<_>>().join(", "),
        card.found.len(),
        card.found.keys().take(4).map(|o| start + o).collect::<Vec<_>>(),
    );
}
