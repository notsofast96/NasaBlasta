//! Where the title's job threads run, for `crate::tryout` (tic-786e). Written for
//! a processor of 32 cores whose other hardware threads are 32 to 63 and
//! whose third-level caches serve four cores each.

use std::sync::Mutex;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetThreadDescription, GetThreadPriority, GetThreadTimes, OpenThread, SetThreadAffinityMask, THREAD_ALL_ACCESS,
};

use super::Idea;

/// The console processors the title asked for its threads, by thread id.
static ASKED: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());

/// The title asked for `thread` to run on the console processors `mask`.
pub fn asked(thread: HANDLE, mask: usize) {
    // SAFETY: the title's handle.
    let id = unsafe { windows_sys::Win32::System::Threading::GetThreadId(thread) };
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    asked.retain(|a| a.0 != id);
    asked.push((id, mask));
}

fn threads() -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: the snapshot is this function's; the entry says its size.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if all == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: THREADENTRY32 = std::mem::zeroed();
        entry.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut more = Thread32First(all, &mut entry);
        while more != 0 {
            if entry.th32OwnerProcessID == GetCurrentProcessId() {
                found.push(entry.th32ThreadID);
            }
            more = Thread32Next(all, &mut entry);
        }
        CloseHandle(all);
    }
    found.sort_unstable();
    found
}

fn with<R>(id: u32, f: impl FnOnce(HANDLE) -> R) -> Option<R> {
    // SAFETY: opened and closed here.
    unsafe {
        let thread = OpenThread(THREAD_ALL_ACCESS, 0, id);
        if thread.is_null() {
            return None;
        }
        let out = f(thread);
        CloseHandle(thread);
        Some(out)
    }
}

/// Processor time so far, in ms.
fn worked(thread: HANDLE) -> u64 {
    let mut t: [FILETIME; 4] = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [made, ended, kernel, user] = &mut t;
    // SAFETY: room for the four.
    unsafe { GetThreadTimes(thread, made, ended, kernel, user) };
    [t[2], t[3]].iter().map(|t| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)).sum::<u64>() / 10_000
}

const ALL: usize = !0;
/// The cores `from..to` with both their hardware threads.
const fn cores(from: usize, to: usize) -> usize {
    let one = ((1usize << (to - from)) - 1) << from;
    one | one << 32
}

/// What a thread does in a frame.
#[derive(Clone, Copy, PartialEq)]
enum Work {
    Job,
    Records,
    Translates,
    Other,
}

/// By what the title asked for it: eight of its job threads have console
/// processors 0 to 7; five more share 8 to 12 with the recording threads,
/// which have a lower priority.
fn work(id: u32) -> Work {
    let asked = ASKED.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|a| a.0 == id).map(|a| a.1);
    // SAFETY: a thread of this process.
    let priority = || with(id, |thread| unsafe { GetThreadPriority(thread) });
    match asked {
        Some(0xff) => Work::Job,
        Some(0x1f00) if priority() == Some(1) => Work::Job,
        Some(0x1f00) => Work::Records,
        Some(_) => Work::Other,
        None if with(id, named).is_some_and(|name| name.starts_with("larp-list-")) => Work::Translates,
        None => Work::Other,
    }
}

fn named(thread: HANDLE) -> String {
    let mut name = std::ptr::null_mut();
    // SAFETY: a terminated string, freed as the call asks.
    unsafe {
        if GetThreadDescription(thread, &mut name) < 0 || name.is_null() {
            return String::new();
        }
        let len = (0..).take_while(|&i| *name.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        windows_sys::Win32::Foundation::LocalFree(name.cast());
        out
    }
}

/// Places the threads for `idea` (none: everywhere).
pub(super) fn place(idea: Option<Idea>) {
    const JOBS: usize = 13;
    static PLACED: Mutex<bool> = Mutex::new(false);
    let mut placed = PLACED.lock().unwrap_or_else(|e| e.into_inner());
    let ours = matches!(idea, Some(Idea::JobsPinned | Idea::JobsAlone | Idea::AllPinned));
    if !ours && !*placed {
        return;
    }
    *placed = ours;
    let (mut jobs, mut pinned, mut moved, mut refused) = (0, JOBS, 0, 0);
    for id in threads() {
        let work = work(id);
        let mask = match work {
            Work::Job if ours && jobs < JOBS => {
                jobs += 1;
                cores(jobs - 1, jobs)
            }
            Work::Records | Work::Translates if idea == Some(Idea::AllPinned) && pinned < 32 => {
                pinned += 1;
                cores(pinned - 1, pinned)
            }
            _ if matches!(idea, Some(Idea::JobsAlone | Idea::AllPinned)) => cores(JOBS, 32),
            _ => ALL,
        };
        // SAFETY: a thread of this process.
        match with(id, |thread| unsafe { SetThreadAffinityMask(thread, mask) }) {
            Some(0) | None => refused += 1,
            Some(_) => moved += 1,
        }
    }
    tracing::info!(?idea, jobs, others_pinned = pinned - JOBS, moved, refused, "tryout: threads placed");
}

/// `LARP_PIN_THREADS`: threads placed as by [`Idea::AllPinned`] for as long
/// as the title runs, by a thread of its own that looks for new ones. Not
/// while `LARP_TRY` places them.
pub(super) fn keep() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let placing = |i: &(&str, Idea)| matches!(i.1, Idea::JobsPinned | Idea::JobsAlone | Idea::AllPinned);
        if !crate::perf_flags::pin_threads() || super::ideas().iter().any(placing) {
            return;
        }
        let processors = std::thread::available_parallelism().map_or(0, |n| n.get());
        if processors != 64 {
            tracing::info!(processors, "LARP_PIN_THREADS: made for 32 cores with 64 threads; threads stay where they are");
            return;
        }
        if let Err(e) = std::thread::Builder::new().name("larp-cores".into()).spawn(keep_placed) {
            tracing::warn!(error = %e, "LARP_PIN_THREADS: no thread to place the others");
        }
    });
}

fn keep_placed() {
    const JOBS: usize = 13;
    /// A new thread is looked at this often: its name and the title's
    /// request for it come after it is made.
    const LOOKS: u8 = 3;
    // By thread: looks so far, and the core it has for itself.
    let mut known: std::collections::HashMap<u32, (u8, Option<usize>)> = Default::default();
    loop {
        let now = threads();
        known.retain(|id, _| now.binary_search(id).is_ok());
        let mut news = false;
        for id in now {
            let (looks, has) = known.get(&id).copied().unwrap_or((0, None));
            if looks >= LOOKS || has.is_some() {
                continue;
            }
            let among = match work(id) {
                Work::Job => 0..JOBS,
                Work::Records | Work::Translates => JOBS..32,
                Work::Other => 0..0,
            };
            let core = among.into_iter().find(|c| !known.values().any(|k| k.1 == Some(*c)));
            if looks == 0 || core.is_some() {
                let mask = core.map_or(cores(JOBS, 32), |c| cores(c, c + 1));
                // SAFETY: a thread of this process.
                with(id, |thread| unsafe { SetThreadAffinityMask(thread, mask) });
            }
            news |= core.is_some();
            known.insert(id, (looks + 1, core));
        }
        if news {
            let count = |r: std::ops::Range<usize>| known.values().filter(|k| k.1.is_some_and(|c| r.contains(&c))).count();
            tracing::info!(
                jobs = count(0..JOBS),
                recording_and_translating = count(JOBS..32),
                threads = known.len(),
                "threads kept on cores of their own (LARP_PIN_THREADS)"
            );
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// Logs the threads that work most, with what the title asked for them.
pub(super) fn list() {
    static BEFORE: Mutex<Vec<(u32, u64)>> = Mutex::new(Vec::new());
    let mut before = BEFORE.lock().unwrap_or_else(|e| e.into_inner());
    let now: Vec<(u32, u64)> = threads().into_iter().filter_map(|id| Some((id, with(id, worked)?))).collect();
    if !before.is_empty() {
        let asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<_> = now
            .iter()
            .map(|&(id, t)| {
                let was = before.iter().find(|b| b.0 == id).map_or(0, |b| b.1);
                let mask = asked.iter().find(|a| a.0 == id).map(|a| a.1);
                // SAFETY: a thread of this process.
                let priority = with(id, |thread| unsafe { GetThreadPriority(thread) });
                (t - was, id, mask, priority)
            })
            .collect();
        rows.sort_unstable_by_key(|r| std::cmp::Reverse(r.0));
        for (ms, id, mask, priority) in rows.into_iter().take(40) {
            tracing::info!("tryout: thread {id}: {ms} ms, asked for {mask:x?}, priority {priority:?}");
        }
    }
    *before = now;
}
