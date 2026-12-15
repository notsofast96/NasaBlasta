//! Ideas tried while the game runs, for rough answers fast (tic-de2e):
//! `LARP_TRY=<idea>,...` switches each on for a few seconds in turn, with as
//! long without any between, and a line says the frame time of each stretch.
//! One launch holds both sides, so launches need not be compared.
//! `linux/try.py` runs it and reads the lines.

pub mod cores;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::perthread::Count;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Idea {
    /// Nothing changes: what noise looks like.
    Nothing = 1,
    /// Counts draws by their shaders' names. Costs time itself.
    Census,
    /// This share of the draws of things is not passed on to be translated.
    Cut30,
    Cut60,
    Cut90,
    CutAll,
    /// The title's job threads each on a core of its own.
    JobsPinned,
    /// And every other thread on the other cores.
    JobsAlone,
    /// And the recording and the translating threads each on one of those.
    AllPinned,
    /// Draws touch one pixel: how fast it would be if pixels cost nothing.
    /// Breaks the picture.
    NoPixels,
    /// And compute over a surface runs one group.
    NoGpu,
}

const IDEAS: [(&str, Idea); 11] = [
    ("nothing", Idea::Nothing),
    ("census", Idea::Census),
    ("cut30", Idea::Cut30),
    ("cut60", Idea::Cut60),
    ("cut90", Idea::Cut90),
    ("cut-all", Idea::CutAll),
    ("jobs-pinned", Idea::JobsPinned),
    ("jobs-alone", Idea::JobsAlone),
    ("all-pinned", Idea::AllPinned),
    ("no-pixels", Idea::NoPixels),
    ("no-gpu", Idea::NoGpu),
];

/// How long each stretch is, and how much of its start is not counted.
const STRETCH: Duration = Duration::from_millis(3000);
const SETTLE: Duration = Duration::from_millis(400);

/// The [`Idea`] on now; 0 for none.
static NOW: crate::perthread::Line<AtomicUsize> = crate::perthread::Line(AtomicUsize::new(0));

#[inline]
pub(crate) fn on(idea: Idea) -> bool {
    NOW.load(Ordering::Relaxed) == idea as usize
}

fn ideas() -> &'static [(&'static str, Idea)] {
    static ASKED: OnceLock<Vec<(&'static str, Idea)>> = OnceLock::new();
    ASKED.get_or_init(|| {
        let asked = std::env::var("LARP_TRY").unwrap_or_default();
        let mut ideas = Vec::new();
        for word in asked.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            match IDEAS.iter().find(|(name, _)| *name == word) {
                Some(&idea) => ideas.push(idea),
                None => tracing::warn!("LARP_TRY: no idea {word:?}"),
            }
        }
        if !ideas.is_empty() {
            tracing::info!(?ideas, "ideas tried on and off in turn (LARP_TRY): not for playing");
        }
        ideas
    })
}

/// The draws asked about in the stretch there is: of things, over surfaces,
/// and of things not passed on.
static DRAWS: [Count; 3] = [const { Count::new() }; 3];

/// What [`Idea::Census`] counted: by pipeline and kind of draw.
type Counted = HashMap<(usize, &'static str), (String, u64)>;
static COUNTED: Mutex<Option<Counted>> = Mutex::new(None);

/// Whether [`draw`] is to be asked.
#[inline]
pub(crate) fn drawing() -> bool {
    (Idea::Census as usize..=Idea::CutAll as usize).contains(&NOW.load(Ordering::Relaxed))
}

/// A draw with `pipeline`, known again in other frames by `key`: whether it
/// is left out.
pub(crate) fn draw(pipeline: crate::object::This, what: &'static str, surface: bool, key: u64) -> bool {
    if on(Idea::Census) {
        let mut counted = COUNTED.lock().unwrap_or_else(|e| e.into_inner());
        let of = counted.get_or_insert_default().entry((pipeline as usize, what));
        of.or_insert_with(|| (crate::pipeline::names(pipeline), 0)).1 += 1;
    }
    DRAWS[usize::from(surface)].add(1);
    let share = match NOW.load(Ordering::Relaxed) {
        n if n == Idea::Cut30 as usize => 30,
        n if n == Idea::Cut60 as usize => 60,
        n if n == Idea::Cut90 as usize => 90,
        n if n == Idea::CutAll as usize => 100,
        _ => 0,
    };
    let out = !surface && (key >> 32) % 100 < share;
    if out {
        DRAWS[2].add(1);
    }
    out
}

fn census_line(frames: f64) {
    let Some(counted) = COUNTED.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let mut counted: Vec<_> = counted.into_iter().map(|((_, what), (names, n))| (n, what, names)).collect();
    counted.sort_unstable_by_key(|c| std::cmp::Reverse(c.0));
    for (n, what, names) in counted {
        tracing::info!("tryout: census: {:.2} {what} {names}", n as f64 / frames);
    }
}

struct Turn {
    /// Stretches begun; the odd ones have an idea on.
    stretch: usize,
    since: Instant,
    last: Instant,
    /// Frames of the stretch, and the draws run on the host before it.
    frames: u64,
    drawn: u64,
    times: Vec<u32>,
}

/// A frame the title presented.
pub(crate) fn frame(now: Instant) {
    static TURN: Mutex<Option<Turn>> = Mutex::new(None);
    cores::keep();
    let ideas = ideas();
    if ideas.is_empty() {
        return;
    }
    let mut turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let t = turn.get_or_insert_with(|| Turn { stretch: 0, since: now, last: now, frames: 0, drawn: crate::draw::drawn(), times: Vec::new() });
    let of = |stretch: usize| (stretch % 2 == 1).then(|| ideas[stretch / 2 % ideas.len()]);
    if t.last.duration_since(t.since) >= SETTLE {
        t.times.push(now.duration_since(t.last).as_micros() as u32);
    }
    t.last = now;
    t.frames += 1;
    if now.duration_since(t.since) < STRETCH {
        return;
    }
    if !t.times.is_empty() {
        t.times.sort_unstable();
        tracing::info!(
            "tryout: stretch {} {}: {} frames, mean {:.3} ms, median {:.3} ms, {:.0} draws a frame run",
            t.stretch,
            of(t.stretch).map_or("off", |i| i.0),
            t.times.len(),
            t.times.iter().map(|&us| f64::from(us)).sum::<f64>() / t.times.len() as f64 / 1e3,
            f64::from(t.times[t.times.len() / 2]) / 1e3,
            (crate::draw::drawn() - t.drawn) as f64 / t.frames as f64,
        );
        let [things, surfaces, out] = DRAWS.each_ref().map(|n| n.take() as f64 / t.frames as f64);
        if things + surfaces > 0.0 {
            tracing::info!("tryout: of {things:.0} draws of things a frame {out:.0} left out; {surfaces:.0} over surfaces");
        }
        census_line(t.frames as f64);
    }
    t.times.clear();
    (t.frames, t.drawn) = (0, crate::draw::drawn());
    t.stretch += 1;
    t.since = now;
    let next = of(t.stretch).map(|i| i.1);
    NOW.store(next.map_or(0, |i| i as usize), Ordering::Relaxed);
    cores::place(next);
    if matches!(t.stretch, 20 | 21) {
        cores::list();
    }
}
