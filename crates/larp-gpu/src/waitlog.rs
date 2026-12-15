//! Who waits for whom (`LARP_WAITLOG`, tic-2ea5): the waits and wakes of the
//! title's threads, and its calls into the layer, for a few seconds.
//!
//! `LARP_WAITLOG=<file>`: once `<file>.go` exists, they are kept for
//! [`SECONDS`] and written to `<file>`, a line each, in the performance
//! counter's units. `linux/chain.py` asks for it and reads it. Unset, the
//! title's waits are not hooked at all.

use std::cell::OnceCell;
use std::ffi::c_void;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadDescription};

const SECONDS: i64 = 3;

/// A wait that took at least this long has its callers kept.
const CALLERS_FROM: i64 = 500;

struct Event {
    kind: &'static str,
    object: usize,
    from: i64,
    to: i64,
    callers: [usize; 8],
}

struct Thread {
    id: u32,
    name: String,
    events: Mutex<Vec<Event>>,
}

static THREADS: Mutex<Vec<Arc<Thread>>> = Mutex::new(Vec::new());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static UNTIL: AtomicI64 = AtomicI64::new(0);

thread_local! {
    static MINE: OnceCell<Arc<Thread>> = const { OnceCell::new() };
}

fn path() -> Option<&'static str> {
    static PATH: OnceLock<Option<String>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var("LARP_WAITLOG").ok().filter(|p| !p.is_empty())).as_deref()
}

pub fn on() -> bool {
    path().is_some()
}

#[inline]
pub fn active() -> bool {
    ACTIVE.load(Relaxed)
}

pub fn now() -> i64 {
    let mut t = 0;
    // SAFETY: writes the one value.
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut t) };
    t
}

/// Made for the thread's first event; a thread of the title's gets a name by
/// which a system profile knows it.
fn thread() -> Arc<Thread> {
    // SAFETY: no arguments.
    let id = unsafe { GetCurrentThreadId() };
    let name = std::thread::current().name().map(str::to_owned).unwrap_or_else(|| {
        let name = format!("t{id}");
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: this thread, a terminated string.
        unsafe { SetThreadDescription(GetCurrentThread(), wide.as_ptr()) };
        name
    });
    let thread = Arc::new(Thread { id, name, events: Mutex::default() });
    THREADS.lock().unwrap_or_else(|e| e.into_inner()).push(thread.clone());
    thread
}

/// `kind` on `object`, from `from` until now.
pub fn note(kind: &'static str, object: usize, from: i64) {
    if !active() {
        return;
    }
    let to = now();
    let mut callers = [0usize; 8];
    if to - from >= CALLERS_FROM && kind != "wake" {
        // SAFETY: room for as many as asked.
        unsafe {
            windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace(
                1,
                callers.len() as u32,
                callers.as_mut_ptr().cast::<*mut c_void>(),
                std::ptr::null_mut(),
            )
        };
    }
    let _ = MINE.try_with(|mine| {
        let mine = mine.get_or_init(thread);
        mine.events.lock().unwrap_or_else(|e| e.into_inner()).push(Event { kind, object, from, to, callers });
    });
}

/// `object` is about to be signalled by this thread.
#[inline]
pub fn wakes(object: usize) {
    if active() {
        note("wake", object, now());
    }
}

/// A present begins.
pub(crate) fn frame() {
    let Some(path) = path() else { return };
    if active() {
        note("frame", 0, now());
        if now() > UNTIL.load(Relaxed) {
            ACTIVE.store(false, Relaxed);
            let written = std::fs::write(format!("{path}.part"), text()).and_then(|()| std::fs::rename(format!("{path}.part"), path));
            tracing::info!(?written, "the title's waits were kept (LARP_WAITLOG)");
        }
        return;
    }
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let go = format!("{path}.go");
    if FRAMES.fetch_add(1, Relaxed) % 16 == 0 && std::fs::remove_file(&go).is_ok() {
        let mut each = 0;
        // SAFETY: writes the one value.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut each) };
        UNTIL.store(now() + SECONDS * each, Relaxed);
        ACTIVE.store(true, Relaxed);
    }
}

fn text() -> String {
    let mut out = String::new();
    for thread in THREADS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let _ = writeln!(out, "thread {} {}", thread.id, thread.name);
        for e in std::mem::take(&mut *thread.events.lock().unwrap_or_else(|e| e.into_inner())) {
            let _ = write!(out, "{} {:x} {} {}", e.kind, e.object, e.from, e.to);
            for caller in e.callers.iter().take_while(|&&c| c != 0) {
                let _ = write!(out, " {caller:x}");
            }
            out.push('\n');
        }
    }
    out
}
