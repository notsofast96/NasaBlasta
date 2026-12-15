//! The dev console (`tic-87ed`): `~` opens a command line in the bottom
//! left corner; while it is open the title gets no keys. It turns groups of
//! the title's work off (`larp_gpu::groups`), runs them every Nth frame or
//! shades them coarser, sets the layer's settings, and saves and loads all
//! of that as named profiles: files of console commands beside the
//! settings file (`profiles/<name>.txt`), read and written only by `save`
//! and `load`. `default` is the state at the first start of the console's
//! profiles; `save default` replaces it.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use larp_gpu::groups::{self, COUNT, GROUPS, RATE_NAMES};
use larp_gpu::overlay::{self, Band, Panel, Row, Span, Tone};

static OPEN: AtomicBool = AtomicBool::new(false);

struct Console {
    line: String,
    out: VecDeque<(String, Tone)>,
    history: Vec<String>,
    /// Where Up and Down are in `history` (its length: the line typed).
    at: usize,
}

static CONSOLE: Mutex<Option<Console>> = Mutex::new(None);

const COLUMNS: u16 = 78;
const OUT_ROWS: usize = 14;
const HELP: &[&str] = &[
    "groups                     each group, its card ms and state",
    "off|on <group|all|text>    a group, every group, or programs named with text",
    "every <group|all> <n>      run once in n frames (1: every frame)",
    "rate <group|all> <rate>    shading rate of its draws: 1x1 1x2 2x1 2x2",
    "timing on|off              card time by group, under the F3 panel",
    "bias <-2..2>  aniso <0..16>  samplers made from now on (0: title's)",
    "set <option> <value>       a setting (as F10); get <option>; find <text>",
    "save|load <name>  profiles  profiles of all of this; load default",
    "clear   close (or ~ / Esc)",
];

/// Whether the console takes the keys.
pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

fn with<R>(f: impl FnOnce(&mut Console) -> R) -> R {
    let mut c = CONSOLE.lock().unwrap_or_else(|e| e.into_inner());
    let c = c.get_or_insert_with(|| Console {
        line: String::new(),
        out: VecDeque::from([("dev console: help for the commands".to_owned(), Tone::Dim)]),
        history: Vec::new(),
        at: 0,
    });
    f(c)
}

fn say(c: &mut Console, text: impl Into<String>, tone: Tone) {
    for line in text.into().lines() {
        c.out.push_back((line.to_owned(), tone));
    }
    while c.out.len() > OUT_ROWS {
        c.out.pop_front();
    }
}

fn show(c: &Console) {
    let mut rows: Vec<Row> = c
        .out
        .iter()
        .map(|(text, tone)| Row {
            band: Band::Plain,
            spans: vec![Span {
                column: 0,
                text: text.clone(),
                tone: *tone,
            }],
        })
        .collect();
    rows.push(Row {
        band: Band::Rule,
        spans: Vec::new(),
    });
    let tail: String = {
        let n = c.line.chars().count();
        c.line
            .chars()
            .skip(n.saturating_sub(usize::from(COLUMNS) - 3))
            .collect()
    };
    rows.push(Row {
        band: Band::Plain,
        spans: vec![Span {
            column: 0,
            text: format!("> {tail}_"),
            tone: Tone::Value,
        }],
    });
    overlay::show_console(Panel {
        columns: COLUMNS,
        rows,
    });
}

/// A message of the presenter window (`crate::modules::gameinput::mouse`):
/// true when the console took it.
#[cfg(windows)]
pub fn window_message(message: u32, wparam: usize, lparam: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;
    const TILDE: usize = 0xC0;
    let open = is_open();
    match message {
        wm::WM_KEYDOWN | wm::WM_SYSKEYDOWN => {
            let repeat = (lparam & (1 << 30)) != 0;
            if wparam == TILDE && !repeat {
                set_open(!open);
                return true;
            }
            if !open {
                return false;
            }
            key(wparam);
            true
        }
        wm::WM_KEYUP | wm::WM_SYSKEYUP | wm::WM_CHAR | wm::WM_SYSCHAR | wm::WM_DEADCHAR => {
            open || wparam == TILDE
        }
        _ => false,
    }
}

fn set_open(open: bool) {
    OPEN.store(open, Ordering::Relaxed);
    if open {
        with(|c| show(c));
    } else {
        overlay::hide_console();
    }
}

#[cfg(windows)]
fn shift() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
    // SAFETY: a plain query.
    unsafe { GetKeyState(0x10) < 0 }
}

#[cfg(windows)]
fn key(vk: usize) {
    let shifted = shift();
    with(|c| {
        match vk {
            0x0D => {
                let line = std::mem::take(&mut c.line);
                if !line.trim().is_empty() {
                    c.history.retain(|h| *h != line);
                    c.history.push(line.clone());
                }
                c.at = c.history.len();
                say(c, format!("> {line}"), Tone::Dim);
                if line.trim() == "close" {
                    drop_open();
                    return;
                }
                run_into(c, &line);
            }
            0x1B => {
                drop_open();
                return;
            }
            0x08 => {
                c.line.pop();
            }
            0x26 if c.at > 0 => {
                c.at -= 1;
                c.line = c.history[c.at].clone();
            }
            0x28 if c.at < c.history.len() => {
                c.at += 1;
                c.line = c.history.get(c.at).cloned().unwrap_or_default();
            }
            0x09 => complete(c),
            _ => {
                if let Some(ch) = char_of(vk, shifted) {
                    c.line.push(ch);
                }
            }
        }
        if is_open() {
            show(c);
        }
    });
}

/// Closes from inside [`with`] (the lock is held: no [`show`] after).
fn drop_open() {
    OPEN.store(false, Ordering::Relaxed);
    overlay::hide_console();
}

fn char_of(vk: usize, shifted: bool) -> Option<char> {
    let vk = vk as u32;
    Some(match vk {
        0x41..=0x5A => char::from_u32(vk + if shifted { 0 } else { 0x20 })?,
        0x30..=0x39 if !shifted => char::from_u32(vk)?,
        0x60..=0x69 => char::from_u32(vk - 0x30)?,
        0x20 => ' ',
        0xBD | 0x6D => {
            if shifted && vk == 0xBD {
                '_'
            } else {
                '-'
            }
        }
        0xBE | 0x6E => '.',
        0xBB => {
            if shifted {
                '+'
            } else {
                '='
            }
        }
        0x6B => '+',
        0xBF => '/',
        0xBA => ':',
        0xBC => ',',
        _ => return None,
    })
}

/// Tab: the last word completed from the commands, groups and options.
fn complete(c: &mut Console) {
    let (head, word) = match c.line.rfind(' ') {
        Some(i) => (c.line[..=i].to_owned(), c.line[i + 1..].to_owned()),
        None => (String::new(), c.line.clone()),
    };
    let commands = [
        "groups", "off", "on", "every", "rate", "timing", "bias", "aniso", "set", "get", "find",
        "save", "load", "profiles", "clear", "close", "help",
    ];
    let mut words: Vec<String> = if head.is_empty() {
        commands.iter().map(|s| (*s).to_owned()).collect()
    } else if head.starts_with("set ") || head.starts_with("get ") {
        crate::settings::keys()
            .into_iter()
            .map(str::to_owned)
            .collect()
    } else if head.starts_with("load ") {
        profiles()
    } else {
        GROUPS
            .iter()
            .map(|g| g.key.to_owned())
            .chain(["all".to_owned()])
            .collect()
    };
    words.retain(|w| w.starts_with(&word));
    match words.len() {
        0 => {}
        1 => c.line = format!("{head}{} ", words[0]),
        _ => {
            let common = words.iter().skip(1).fold(words[0].clone(), |a, w| {
                a.chars()
                    .zip(w.chars())
                    .take_while(|(x, y)| x == y)
                    .map(|(x, _)| x)
                    .collect()
            });
            c.line = format!("{head}{common}");
            let list = words.join(" ");
            say(c, list, Tone::Dim);
        }
    }
}

fn profiles_dir() -> Option<PathBuf> {
    crate::settings::folder().map(|f| f.join("profiles"))
}

fn profiles() -> Vec<String> {
    let mut names: Vec<String> = profiles_dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            e.ok()?
                .file_name()
                .to_str()?
                .strip_suffix(".txt")
                .map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

/// The state as console commands, which a profile holds.
fn state_commands() -> Vec<String> {
    let mut lines = vec![
        "on all".to_owned(),
        "every all 1".to_owned(),
        "rate all 1x1".to_owned(),
    ];
    for (i, g) in GROUPS.iter().enumerate() {
        let i = i as u8;
        if groups::is_off(i) {
            lines.push(format!("off {}", g.key));
        }
        if groups::every(i) > 1 {
            lines.push(format!("every {} {}", g.key, groups::every(i)));
        }
        if groups::rate(i) != 0 {
            lines.push(format!(
                "rate {} {}",
                g.key,
                RATE_NAMES[usize::from(groups::rate(i))]
            ));
        }
    }
    for p in groups::patterns() {
        lines.push(format!("off {p}"));
    }
    lines.push(format!("bias {}", larp_gpu::sampler::bias()));
    lines.push(format!("aniso {}", larp_gpu::sampler::anisotropy()));
    for (key, value) in crate::settings::wanted_values() {
        lines.push(format!("set {key} {value}"));
    }
    lines
}

/// Writes profile `name`; with `only_new`, only if there is none.
fn save(name: &str, only_new: bool) -> Result<PathBuf, String> {
    let dir = profiles_dir().ok_or("no settings file is loaded")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}.txt"));
    if only_new && path.exists() {
        return Ok(path);
    }
    let text = format!(
        "# MiniXS dev console profile: console commands, run in order by `load {name}`\n{}\n",
        state_commands().join("\n")
    );
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Runs one command line; what it says goes to the console's lines.
pub fn run(line: &str) -> Vec<String> {
    let mut said = Vec::new();
    with(|c| {
        let before = c.out.len();
        run_into(c, line);
        said = c
            .out
            .iter()
            .skip(before.min(c.out.len()))
            .map(|(t, _)| t.clone())
            .collect();
    });
    said
}

fn run_into(c: &mut Console, line: &str) {
    // The state when the console first runs anything is the default profile.
    static DEFAULT: std::sync::Once = std::sync::Once::new();
    DEFAULT.call_once(|| {
        if let Err(e) = save("default", true) {
            tracing::warn!("dev console: the default profile was not written: {e}");
        }
    });
    let words: Vec<&str> = line.split_whitespace().collect();
    let Some((&command, args)) = words.split_first() else {
        return;
    };
    let arg = |i: usize| args.get(i).copied();
    let result: Result<String, String> = match command {
        "help" | "?" => Ok(HELP.join("\n")),
        "clear" => {
            c.out.clear();
            Ok(String::new())
        }
        "groups" => Ok(groups_text()),
        "off" | "on" => match arg(0) {
            None => Err(format!("{command} <group|all|text>")),
            Some("all") => {
                if command == "on" {
                    for i in 0..COUNT {
                        groups::set_off(i as u8, false);
                    }
                    for p in groups::patterns() {
                        groups::set_pattern(&p, false);
                    }
                    Ok("every group on".to_owned())
                } else {
                    let n = (0..COUNT)
                        .filter(|&i| groups::set_off(i as u8, true))
                        .count();
                    Ok(format!("{n} groups off (culling and ours stay on)"))
                }
            }
            Some(word) => match groups::find(word) {
                Some(g) if groups::set_off(g, command == "off") => {
                    Ok(format!("{} {command}", GROUPS[usize::from(g)].label))
                }
                Some(g) => Err(format!("{} stays on", GROUPS[usize::from(g)].label)),
                None => {
                    groups::set_pattern(word, command == "off");
                    Ok(format!("programs named with \"{word}\" {command}"))
                }
            },
        },
        "every" => match (arg(0), arg(1).and_then(|n| n.parse::<u8>().ok())) {
            (Some(target), Some(n)) => each_group(target, |g| groups::set_every(g, n))
                .map(|names| format!("{names}: once in {} frames", n.max(1))),
            _ => Err("every <group|all> <n>".to_owned()),
        },
        "rate" => match (
            arg(0),
            arg(1).and_then(|r| RATE_NAMES.iter().position(|n| *n == r)),
        ) {
            (Some(target), Some(r)) => each_group(target, |g| groups::set_rate(g, r as u8))
                .map(|names| format!("{names}: {}", RATE_NAMES[r])),
            _ => Err("rate <group|all> <1x1|1x2|2x1|2x2>".to_owned()),
        },
        "timing" => match arg(0) {
            Some("on") => {
                larp_gpu::cardzones::set_by_group(true);
                if larp_gpu::overlay::perf::mode() != larp_gpu::overlay::perf::Mode::Full {
                    larp_gpu::overlay::perf::set_mode(larp_gpu::overlay::perf::Mode::Full);
                }
                if larp_gpu::cardzones::by_group() {
                    Ok("card time by group under the F3 panel (one frame in 7 timed)".to_owned())
                } else {
                    Err("LARP_CARD_TIMES is set: it times everything already".to_owned())
                }
            }
            Some("off") => {
                larp_gpu::cardzones::set_by_group(false);
                Ok("group timing off".to_owned())
            }
            _ => Err("timing on|off".to_owned()),
        },
        "bias" => match arg(0).and_then(|v| v.parse::<f32>().ok()) {
            Some(b) => {
                larp_gpu::sampler::set_bias(b);
                Ok(format!(
                    "mip bias {:+.2} for samplers made from now on",
                    larp_gpu::sampler::bias()
                ))
            }
            None => Ok(format!("bias {:+.2}", larp_gpu::sampler::bias())),
        },
        "aniso" => match arg(0).and_then(|v| v.parse::<u8>().ok()) {
            Some(n) => {
                larp_gpu::sampler::set_anisotropy(n);
                Ok(match larp_gpu::sampler::anisotropy() {
                    0 => "anisotropy: the title's".to_owned(),
                    n => format!("anisotropy {n}x for samplers made from now on"),
                })
            }
            None => Ok(format!("aniso {}", larp_gpu::sampler::anisotropy())),
        },
        "set" => match (
            arg(0),
            args.get(1..).map(|v| v.join(" ")).filter(|v| !v.is_empty()),
        ) {
            (Some(key), Some(value)) => crate::settings::choose(key, &value).map(|()| {
                let now = crate::settings::describe(key).map(|d| d.0).unwrap_or(value);
                format!("{key} = {now}")
            }),
            _ => Err("set <option> <value>".to_owned()),
        },
        "get" => match arg(0).and_then(crate::settings::describe) {
            Some((now, values)) => Ok(format!(
                "{} = {now}\nvalues: {values}",
                arg(0).unwrap_or_default()
            )),
            None => Err("get <option> (find <text> lists them)".to_owned()),
        },
        "find" => {
            let text = arg(0).unwrap_or_default().to_ascii_lowercase();
            let keys: Vec<&str> = crate::settings::keys()
                .into_iter()
                .filter(|k| k.contains(&text))
                .collect();
            Ok(if keys.is_empty() {
                "none".to_owned()
            } else {
                wrap(&keys.join(" "))
            })
        }
        "save" => match arg(0) {
            Some(name) if valid_name(name) => {
                save(name, false).map(|p| format!("saved {}", p.display()))
            }
            _ => Err("save <name> (letters, digits, - and _)".to_owned()),
        },
        "load" => match arg(0) {
            Some(name) if valid_name(name) => load(c, name),
            _ => Err("load <name>".to_owned()),
        },
        "profiles" => Ok(wrap(&profiles().join(" "))),
        _ => Err(format!("{command}: no such command (help)")),
    };
    match result {
        Ok(text) if text.is_empty() => {}
        Ok(text) => say(c, text, Tone::Text),
        Err(text) => say(c, text, Tone::Fixed),
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

fn load(c: &mut Console, name: &str) -> Result<String, String> {
    let path = profiles_dir()
        .ok_or("no settings file is loaded")?
        .join(format!("{name}.txt"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut failed = 0;
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let before = c.out.len();
        run_into(c, line);
        // Each command's answer is dropped; a failure is kept.
        let said: Vec<(String, Tone)> = c.out.drain(before.min(c.out.len())..).collect();
        if let Some(e) = said.into_iter().find(|(_, t)| *t == Tone::Fixed) {
            failed += 1;
            say(c, format!("{line}: {}", e.0), Tone::Fixed);
        }
    }
    Ok(format!(
        "loaded {name}{}",
        if failed > 0 {
            format!(", {failed} lines refused")
        } else {
            String::new()
        }
    ))
}

/// Runs `set` on group `target` or on every group (`all`); the names of those it took.
fn each_group(target: &str, mut set: impl FnMut(u8) -> bool) -> Result<String, String> {
    if target == "all" {
        let n = (0..COUNT).filter(|&i| set(i as u8)).count();
        return Ok(format!("{n} groups"));
    }
    let g = groups::find(target).ok_or_else(|| format!("{target}: no such group (groups)"))?;
    if set(g) {
        Ok(GROUPS[usize::from(g)].label.to_owned())
    } else {
        Err(format!("{} can't", GROUPS[usize::from(g)].label))
    }
}

fn groups_text() -> String {
    let (ms, measured) = groups::times();
    let timed = measured > 0 && larp_gpu::cardzones::by_group();
    let mut lines = Vec::new();
    for (i, g) in GROUPS.iter().enumerate() {
        let i8 = i as u8;
        let mut state = Vec::new();
        if groups::is_off(i8) {
            state.push("off".to_owned());
        }
        if groups::every(i8) > 1 {
            state.push(format!("1/{}", groups::every(i8)));
        }
        if groups::rate(i8) != 0 {
            state.push(RATE_NAMES[usize::from(groups::rate(i8))].to_owned());
        }
        let ms = if timed {
            format!("{:6.2} ms", ms[i])
        } else {
            String::new()
        };
        lines.push(format!(
            "{:<10} {:<17} {ms:>9}  {}",
            g.key,
            g.label,
            state.join(" ")
        ));
    }
    let patterns = groups::patterns();
    if !patterns.is_empty() {
        lines.push(format!("off by name: {}", patterns.join(" ")));
    }
    if !timed {
        lines.push("(timing on for the card ms)".to_owned());
    }
    lines.join("\n")
}

fn wrap(text: &str) -> String {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("never empty");
        if !line.is_empty() && line.len() + 1 + word.len() > usize::from(COLUMNS) {
            lines.push(word.to_owned());
        } else {
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_type_the_command_characters() {
        assert_eq!(char_of(0x41, false), Some('a'));
        assert_eq!(char_of(0x41, true), Some('A'));
        assert_eq!(char_of(0x32, false), Some('2'));
        assert_eq!(char_of(0xBD, true), Some('_'));
        assert_eq!(char_of(0xBE, false), Some('.'));
        assert_eq!(char_of(0x67, false), Some('7'));
    }

    #[test]
    fn groups_switch_and_come_back() {
        let said = run("off foliage");
        assert!(said.iter().any(|l| l.contains("foliage off")), "{said:?}");
        assert!(groups::is_off(groups::find("foliage").unwrap()));
        let said = run("off culling");
        assert!(said.iter().any(|l| l.contains("stays on")), "{said:?}");
        run("every shadows 2");
        run("rate foliage 2x2");
        let lines = state_commands();
        assert!(lines.contains(&"off foliage".to_owned()));
        assert!(lines.contains(&"every shadows 2".to_owned()));
        assert!(lines.contains(&"rate foliage 2x2".to_owned()));
        run("on all");
        run("every all 1");
        run("rate all 1x1");
        assert!(!groups::is_off(groups::find("foliage").unwrap()));
        assert_eq!(groups::every(groups::find("shadows").unwrap()), 1);
        assert!(run("bogus").iter().any(|l| l.contains("no such command")));
    }
}
