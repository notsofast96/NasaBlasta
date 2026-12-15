//! The fed heap's small announcements of a submission as one parcel: their
//! bytes packed in upload memory behind a list of where each goes, which a
//! shader writes to their places ([`super::scatter`], tic-1c91). As copies
//! they cost the copy queue and the submitting thread by their number,
//! 18,000 a frame in a busy view.
//!
//! Nothing but the announced bytes is written. Joining copies across the
//! gaps between them instead would overwrite what shaders store there: most
//! announcements lie in frame heap 1, which the card writes too.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use super::Queued;
use crate::staging::{Made, Piece, Staging};

/// A longer announcement is a copy of its own.
const SMALL_MOST: usize = 4096;
/// Bytes a feed keeps between submissions; past it announcements are copies
/// of their own.
const KEPT_MOST: usize = 4 << 20;
/// Dwords one job of the shader moves at most (`scatter.hlsl`).
const JOB_MOST: u32 = 32;
/// The heap's bytes a job's word can name.
pub(super) const HEAP_MOST: u64 = 4 << 26;

/// An announcement kept: `len` bytes from `from` of feed `feed`'s bytes, to
/// offset `at` of the card buffer. `seq`: [`Queued`]'s.
#[derive(Clone, Copy)]
struct Small {
    at: u64,
    seq: u64,
    from: u32,
    len: u16,
    feed: u8,
}

impl Small {
    fn end(&self) -> u64 {
        self.at + u64::from(self.len)
    }
}

/// A feed's announcements kept for the next submission.
pub(super) struct Kept {
    smalls: Vec<Small>,
    bytes: Vec<u8>,
}

impl Kept {
    pub(super) const fn new() -> Kept {
        Kept { smalls: Vec::new(), bytes: Vec::new() }
    }

    /// Whether `len` bytes for offset `at` of the heap are kept here, not
    /// copied on their own.
    pub(super) fn takes(&self, at: usize, len: usize) -> bool {
        len <= SMALL_MOST && (at | len) % 4 == 0 && self.bytes.len() + len <= KEPT_MOST && super::scatter::ready()
    }

    /// Keeps `len` bytes for offset `at`, which `fill` writes.
    pub(super) fn keep(&mut self, at: usize, len: usize, seq: u64, fill: impl FnOnce(*mut u8)) {
        let from = self.bytes.len();
        self.bytes.reserve(len);
        // SAFETY: room for the bytes was just made, and `fill` writes them.
        unsafe {
            fill(self.bytes.as_mut_ptr().add(from));
            self.bytes.set_len(from + len);
        }
        self.smalls.push(Small { at: at as u64, seq, from: from as u32, len: len as u16, feed: 0 });
    }

    /// Copies the announcement kept last to `to`, of its length.
    #[cfg(feature = "diagnostics")]
    pub(super) fn last(&self, to: &mut [u8]) {
        to.copy_from_slice(&self.bytes[self.bytes.len() - to.len()..]);
    }
}

/// Whether `[from, to)` meets one of `ranges` (sorted and apart).
pub(super) fn meets(ranges: &[(u64, u64)], from: u64, to: u64) -> bool {
    let i = ranges.partition_point(|r| r.1 <= from);
    ranges.get(i).is_some_and(|r| r.0 < to)
}

/// Sorts `ranges` and joins those that meet.
pub(super) fn join(ranges: &mut Vec<(u64, u64)>) {
    ranges.sort_unstable();
    ranges.dedup_by(|next, last| {
        let met = next.0 <= last.1;
        if met {
            last.1 = last.1.max(next.1);
        }
        met
    });
}

/// Packs what `smalls` writes into `jobs` and `data`, no byte of the heap
/// twice: where announcements overlap, the later one's bytes stand. Those
/// that overlap a copy of their own (`apart`, sorted and apart), or one
/// another of these that does, are left to `alone`: they go as copies, by
/// number. `ranges`: what `jobs` write, in order.
///
/// A job is two dwords: the heap's dword, with the dwords to move less one
/// in the top six bits; and the byte of `data` they come from.
fn pack(
    smalls: &mut [Small],
    bytes: &[Vec<u8>],
    apart: &[(u64, u64)],
    jobs: &mut Vec<[u32; 2]>,
    data: &mut Vec<u8>,
    ranges: &mut Vec<(u64, u64)>,
    alone: &mut Vec<Small>,
) {
    smalls.sort_unstable_by_key(|s| (s.at, s.seq));
    let of = |s: &Small| &bytes[usize::from(s.feed)][s.from as usize..][..usize::from(s.len)];
    let mut first = 0;
    while first < smalls.len() {
        // Those that overlap, directly or through each other.
        let (at, mut end) = (smalls[first].at, smalls[first].end());
        let mut last = first + 1;
        while last < smalls.len() && smalls[last].at < end {
            end = end.max(smalls[last].end());
            last += 1;
        }
        let group = &mut smalls[first..last];
        first = last;
        if meets(apart, at, end) {
            alone.extend_from_slice(group);
            continue;
        }
        match ranges.last_mut() {
            Some(r) if r.1 == at => r.1 = end,
            _ => ranges.push((at, end)),
        }
        let from = data.len();
        if let [s] = group {
            data.extend_from_slice(of(s));
        } else {
            // (They leave no gap: each begins inside those before it.)
            data.resize(from + (end - at) as usize, 0);
            group.sort_unstable_by_key(|s| s.seq);
            for s in group.iter() {
                data[from + (s.at - at) as usize..][..usize::from(s.len)].copy_from_slice(of(s));
            }
        }
        let (mut to, mut from, mut left) = ((at / 4) as u32, from as u32, ((end - at) / 4) as u32);
        while left > 0 {
            let n = left.min(JOB_MOST);
            jobs.push([to | (n - 1) << 26, from]);
            (to, from, left) = (to + n, from + 4 * n, left - n);
        }
    }
}

/// What a submission's parcel is in upload memory: [`pack`]'s jobs at
/// `offset`, its data behind them at `data`.
pub(super) struct Parcel {
    pub(super) buffer: ID3D12Resource,
    pub(super) offset: u64,
    pub(super) data: u64,
    pub(super) jobs: u32,
    /// What of the heap it writes, sorted and apart.
    pub(super) ranges: Vec<(u64, u64)>,
    pub(super) arena: Option<usize>,
}

/// What a submission packs with; used under the submission lock alone, but
/// for [`trim`] and [`reclaim`].
pub(super) struct Packer {
    staging: Staging,
    smalls: Vec<Small>,
    /// Each feed's kept bytes, swapped with the feed's own.
    bytes: Vec<Vec<u8>>,
    apart: Vec<(u64, u64)>,
    jobs: Vec<[u32; 2]>,
    data: Vec<u8>,
    alone: Vec<Small>,
}

pub(super) static PACKER: Mutex<Packer> = Mutex::new(Packer {
    staging: Staging::new("upload memory of the fed graphics heap's parcels", super::uploads_made),
    smalls: Vec::new(),
    bytes: Vec::new(),
    apart: Vec::new(),
    jobs: Vec::new(),
    data: Vec::new(),
    alone: Vec::new(),
});

impl Packer {
    /// Takes what feed `i` kept, under its lock.
    pub(super) fn take(&mut self, i: usize, kept: &mut Kept) {
        if self.bytes.len() <= i {
            self.bytes.resize_with(i + 1, Vec::new);
        }
        self.smalls.extend(kept.smalls.drain(..).map(|s| Small { feed: i as u8, ..s }));
        self.bytes[i].clear();
        std::mem::swap(&mut self.bytes[i], &mut kept.bytes);
    }

    /// Upload memory for `len` bytes, taken by submission `number`.
    fn cut(staging: &mut Staging, len: u64, number: u64) -> Option<Piece> {
        let mut made: Option<Made> = None;
        loop {
            match staging.cut_from(len, &mut made) {
                Ok(piece) => {
                    staging.taken(piece.arena, number);
                    return Some(piece);
                }
                Err(want) => match want.make() {
                    Some(m) => made = Some(m),
                    None => {
                        super::no_upload_memory();
                        return None;
                    }
                },
            }
        }
    }

    /// The parcel of what was taken, for submission `number` beside the
    /// copies `large`; those that overlap one of these are added to them.
    pub(super) fn parcel(&mut self, number: u64, large: &mut Vec<Vec<Queued>>) -> Option<Parcel> {
        if self.smalls.is_empty() {
            return None;
        }
        let begun = std::time::Instant::now();
        let Packer { staging, smalls, bytes, apart, jobs, data, alone } = self;
        apart.clear();
        apart.extend(large.iter().flatten().map(|q| (q.at, q.at + q.len)));
        join(apart);
        jobs.clear();
        data.clear();
        alone.clear();
        let mut ranges = Vec::new();
        pack(smalls, bytes, apart, jobs, data, &mut ranges, alone);

        let mut copies = Vec::with_capacity(alone.len());
        alone.sort_unstable_by_key(|s| s.seq);
        for s in alone.iter() {
            let len = u64::from(s.len);
            let Some(Piece { buffer, offset, data, arena }) = Packer::cut(staging, len, number) else { continue };
            let from = &bytes[usize::from(s.feed)][s.from as usize..][..usize::from(s.len)];
            // SAFETY: mapped upload memory of the announcement's length.
            unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), data, from.len()) };
            copies.push(Queued { buffer, offset, arena, at: s.at, len, seq: s.seq });
        }
        large.push(copies);

        let head = size_of_val(jobs.as_slice()).next_multiple_of(16);
        let parcel = if jobs.is_empty() {
            None
        } else {
            Packer::cut(staging, (head + data.len()) as u64, number).map(|piece| {
                // SAFETY: mapped upload memory for the jobs and the data.
                unsafe {
                    std::ptr::copy_nonoverlapping(jobs.as_ptr().cast(), piece.data, size_of_val(jobs.as_slice()));
                    std::ptr::copy_nonoverlapping(data.as_ptr(), piece.data.add(head), data.len());
                }
                Parcel {
                    buffer: piece.buffer,
                    offset: piece.offset,
                    data: piece.offset + head as u64,
                    jobs: jobs.len() as u32,
                    ranges,
                    arena: piece.arena,
                }
            })
        };
        for (sum, n) in COUNTS.iter().zip([
            1,
            smalls.len() as u64,
            jobs.len() as u64,
            data.len() as u64,
            alone.len() as u64,
            begun.elapsed().as_micros() as u64,
        ]) {
            sum.fetch_add(n, Ordering::Relaxed);
        }
        smalls.clear();
        parcel
    }
}

/// Since the last [`line`]: parcels, their announcements, jobs and bytes,
/// the announcements that went as copies, microseconds packing took.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Behind `super::line`.
pub(super) fn line(frames: f64) {
    let c = COUNTS.each_ref().map(|c| c.swap(0, Ordering::Relaxed) as f64 / frames);
    if c[0] > 0.0 {
        tracing::info!(
            "the fed graphics heap's parcels (LARP_HEAP_SCATTER), per frame: {:.1} of {:.0} announcements, {:.0} jobs, \
             {:.2} MB; {:.1} announcements as copies; packed in {:.0} microseconds",
            c[0],
            c[1],
            c[2],
            c[3] / 1e6,
            c[4],
            c[5],
        );
    }
}

pub(super) fn trim(finished: u64, now: u64) -> Vec<ID3D12Resource> {
    PACKER.try_lock().map(|mut p| p.staging.trim(finished, now)).unwrap_or_default()
}

pub(super) fn reclaim(finished: u64, keep_idle: usize) {
    let reclaimed = PACKER.lock().unwrap_or_else(|e| e.into_inner()).staging.reclaim_idle(finished, keep_idle);
    drop(reclaimed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heap as the shader leaves it, and how many announcements were
    /// left out; `of`: `(at, len, seq)`, each of its number's byte.
    fn scattered(of: &[(u64, u16, u64)], apart: &[(u64, u64)]) -> (Vec<u8>, usize) {
        let mut bytes = vec![Vec::new(), Vec::new()];
        let mut smalls: Vec<Small> = of
            .iter()
            .enumerate()
            .map(|(i, &(at, len, seq))| {
                let from = bytes[i % 2].len();
                bytes[i % 2].resize(from + usize::from(len), seq as u8);
                Small { at, seq, from: from as u32, len, feed: (i % 2) as u8 }
            })
            .collect();
        let (mut jobs, mut data, mut ranges, mut alone) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        pack(&mut smalls, &bytes, apart, &mut jobs, &mut data, &mut ranges, &mut alone);
        let mut heap = vec![0u8; 8192];
        for [to, from] in jobs {
            let (to, n) = ((to & ((1 << 26) - 1)) as usize * 4, ((to >> 26) + 1) as usize * 4);
            assert!(n <= JOB_MOST as usize * 4);
            for k in 0..n {
                assert_eq!(heap[to + k], 0, "a byte written twice");
                heap[to + k] = data[from as usize + k];
            }
        }
        for (at, byte) in heap.iter().enumerate() {
            assert_eq!(*byte != 0, meets(&ranges, at as u64, at as u64 + 1));
        }
        (heap, alone.len())
    }

    fn expected(of: &[(u64, u16, u64)]) -> Vec<u8> {
        let mut heap = vec![0u8; 8192];
        let mut of = of.to_vec();
        of.sort_by_key(|o| o.2);
        for (at, len, seq) in of {
            heap[at as usize..][..usize::from(len)].fill(seq as u8);
        }
        heap
    }

    #[test]
    fn a_parcel_writes_the_announced_bytes_alone_and_the_latest() {
        for of in [
            vec![(200, 92, 2), (0, 92, 1), (96, 92, 3), (5000, 16, 4)],
            vec![(0, 64, 5), (32, 64, 3), (16, 8, 7), (96, 8, 1), (92, 8, 9)],
            vec![(4, 4096, 1), (4096, 8, 2), (4, 4, 3)],
        ] {
            assert_eq!(scattered(&of, &[]), (expected(&of), 0));
        }
    }

    #[test]
    fn what_overlaps_a_copy_goes_as_one_with_all_that_overlap_it() {
        let of = [(0, 16, 1), (32, 16, 2), (40, 16, 3), (64, 16, 4)];
        assert_eq!(scattered(&of, &[(32, 36)]), (expected(&[of[0], of[3]]), 2));
        assert_eq!(scattered(&of, &[(16, 32), (56, 64)]), (expected(&of), 0));
    }
}
