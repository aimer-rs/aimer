//! The requests only an inspector makes. They are not input: the connection's
//! own thread answers them from the app's shared state.
//!
//! `watch` asks how things stand, `highlight ID` (or `highlight off`) puts a box
//! over an element, and `pick on` (or `pick off`) makes presses in the
//! app choose an element. `frames all` and `frames INDEX` ask for the timings of
//! every kept frame or of those after one, and have frames timed from then on,
//! until `frames off`. `vitals` asks what the app costs and runs on.

use aimer_platform::{frames, inspect};

use crate::Role;

/// The reply to `line`, or `None` if it is not one of these requests.
pub(crate) fn answer(line: &str, role: Role) -> Option<String> {
    let mut words = line.split_ascii_whitespace();
    let request = words.next()?;
    let argument = words.next();
    if request == "frames" && role == Role::Inspector && words.clone().next().is_none() {
        return Some(frame_timings(argument));
    }
    if request == "vitals" && role == Role::Inspector && argument.is_none() {
        let text = vitals().to_string();
        return Some(format!("ok vitals {}\n{text}", text.len()));
    }
    let change: fn(Option<&str>) -> bool = match request {
        "watch" => return Some(format!("ok watch {}\n", inspect::status())),
        "highlight" => highlight,
        "pick" => pick,
        "frames" | "vitals" => |_| false,
        _ => return None,
    };
    // These change what the person at the app sees or what their clicks do, and
    // only an inspector leaving takes them back.
    if role != Role::Inspector {
        return Some("err only an inspector may ask that\n".to_owned());
    }
    if !change(argument) || words.next().is_some() {
        return Some(format!("err not a {request} request\n"));
    }
    inspect::wake();
    Some("ok\n".to_owned())
}

/// What the UI thread said, with the process's own numbers, read now, so asking
/// draws nothing.
fn vitals() -> aimer_platform::vitals::Vitals {
    let process = aimer_profiling::sample_process();
    let mut vitals = aimer_platform::vitals::said();
    vitals.resident = process.resident_bytes;
    vitals.cpu = process.cpu_time;
    let own = [
        ("Aimer", env!("CARGO_PKG_VERSION").to_owned()),
        ("System", format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)),
        ("Process", std::process::id().to_string()),
    ];
    vitals
        .facts
        .splice(0..0, own.map(|(name, value)| (name.to_owned(), value)));
    vitals
}

/// A header with the length of what follows it, as for a tree.
fn frame_timings(argument: Option<&str>) -> String {
    let since = match argument {
        Some("off") => {
            frames::set_recording(false);
            return "ok\n".to_owned();
        }
        Some("all") => None,
        Some(index) => match index.parse() {
            Ok(index) => Some(index),
            Err(_) => return "err not a frames request\n".to_owned(),
        },
        None => return "err not a frames request\n".to_owned(),
    };
    frames::set_recording(true);
    let text = frames::since(since).to_string();
    format!("ok frames {}\n{text}", text.len())
}

fn highlight(argument: Option<&str>) -> bool {
    let element = match argument {
        Some("off") => None,
        Some(id) => match id.parse() {
            Ok(id) => Some(id),
            Err(_) => return false,
        },
        None => return false,
    };
    inspect::set_highlight(element);
    true
}

fn pick(argument: Option<&str>) -> bool {
    match argument {
        Some("on") => inspect::set_picking(true),
        Some("off") => inspect::set_picking(false),
        _ => return false,
    }
    true
}
