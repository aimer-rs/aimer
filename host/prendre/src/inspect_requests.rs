//! The requests only an inspector makes. They are not input: the connection's
//! own thread answers them from the app's shared state.
//!
//! `watch` asks how things stand, `highlight ID` (or `highlight off`) puts a box
//! over an element, and `pick on` (or `pick off`) makes presses in the
//! app choose an element.

use aimer_platform::inspect;

use crate::Role;

/// The reply to `line`, or `None` if it is not one of these requests.
pub(crate) fn answer(line: &str, role: Role) -> Option<String> {
    let mut words = line.split_ascii_whitespace();
    let request = words.next()?;
    let argument = words.next();
    let change: fn(Option<&str>) -> bool = match request {
        "watch" => return Some(format!("ok watch {}\n", inspect::status())),
        "highlight" => highlight,
        "pick" => pick,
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
