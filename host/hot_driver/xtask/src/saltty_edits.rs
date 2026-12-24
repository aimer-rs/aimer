//! Editing sessions on copies of Saltty.
use crate::saltty::Saltty;
use crate::tools::{Fail, command, finish, output, read, serve, sub, wait, write};
use aimer_hot_build::Event;
use std::path::Path;
use std::process::Child;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// A file, a text in it, and what takes its place.
type Edit = (&'static str, &'static str, &'static str);
const BAR: &str = "src/widget/tab_bar.rs";
const STYLE: &str = "src/widget/terminal_style.rs";
const SETTINGS: &str = "src/settings.rs";
/// What each step is, the edits, and whether rustc accepts the result. No edits means back to the original.
const STEPS: [(&str, &[Edit], bool); 6] = [
    (
        "new title text, in orange",
        &[(
            BAR,
            "                items[0].title.as_str()\n            };\n            let muted = self.theme.title_muted;",
            "                \"HOT RELOADED: this title is new\"\n            };\n            let muted = [255, 150, 40, 255];",
        )],
        true,
    ),
    (
        "dark purple background",
        &[(
            SETTINGS,
            "            theme.background[3] = 255;",
            "            theme.background = [60, 20, 90, 255];",
        )],
        true,
    ),
    (
        "green terminal text",
        &[(STYLE, "_ => theme.foreground,", "_ => [90, 255, 130, 255],")],
        true,
    ),
    (
        "a typing mistake (the app keeps running)",
        &[(BAR, "let weight = 400u16;", "let weight = 400u16")],
        false,
    ),
    (
        "mistake fixed, title changed again",
        &[
            (BAR, "let weight = 400u16\n", "let weight = 400u16;\n"),
            (
                BAR,
                "HOT RELOADED: this title is new",
                "SAME SHELL, NEW CODE",
            ),
        ],
        true,
    ),
    ("everything back to the original", &[], true),
];
fn edit(s: &Saltty, copy: &Path, edits: &[Edit]) -> Fail {
    for (file, old, new) in edits {
        write(
            copy.join(file),
            &sub(&read(copy.join(file))?, &[(old, new)])?,
        )?
    }
    if edits.is_empty() {
        for file in [BAR, STYLE, SETTINGS] {
            write(copy.join(file), &read(s.original.join(file))?)?
        }
    }
    Ok(())
}
/// The session without a window.
pub fn rehearse() -> Fail {
    println!("== Saltty, an editing session");
    let s = Saltty::prepare()?;
    let copy = s.copy("edits")?;
    s.compile(&copy, "saltty", false)?;
    let mut names = vec![];
    for (i, (what, edits, good)) in STEPS.iter().enumerate() {
        edit(&s, &copy, edits)?;
        let name = format!("d{i}");
        let result = s.compile(&copy, &name, true);
        println!(
            "  {what}: {}",
            if result.is_ok() {
                "compiled"
            } else {
                "refused by rustc"
            }
        );
        match result {
            Ok(()) => names.push(name),
            Err(e) if *good => return Err(e),
            Err(_) => {}
        }
        if !good && names.last() == Some(&format!("d{i}")) {
            return Err(format!("{what}: compiled"));
        }
    }
    let mut c = s.host(&copy, &["reload"])?;
    let text = output(c.args(&names))?;
    let last = names.len() - 1;
    for (n, name) in names.iter().enumerate() {
        if !text.contains(&format!("shell{n}=alive"))
            || !text.contains(&format!("{name}: "))
            || text.contains("TIMED OUT")
        {
            return Err(format!("the shell did not survive `{name}`:\n{text}"));
        }
    }
    for shown in ["HOT RELOADED: this title is new", "SAME SHELL, NEW CODE"] {
        if !text.contains(shown) {
            return Err(format!("`{shown}` was never on the screen"));
        }
    }
    println!("  one shell lived through all {} reloads", last + 1);
    Ok(())
}
/// Stops the window when a check ends, however it does.
struct Window(Child);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
/// What the app said until it runs the newest code, or `None` when that takes too long.
fn reloaded(events: &Receiver<Event>, limit: Duration) -> Option<Vec<String>> {
    let (end, mut said) = (Instant::now() + limit, vec![]);
    loop {
        match events
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .ok()?
        {
            Event::Current => return Some(said),
            Event::Said(s) => said.push(s),
            _ => {}
        }
    }
}
/// The session in a window, slow enough to watch.
pub fn demo() -> Fail {
    let s = Saltty::prepare()?;
    let copy = s.copy("edits")?;
    let greeting = s.package.out("demo.rc");
    write(
        &greeting,
        "echo \"This shell started at $(date +%T), process $$. Type here at any time.\"\n",
    )?;
    serve(&s.session(&copy)?, |server, events| {
        let mut c = s.host(&copy, &["window"])?;
        c.env("ENV", &greeting).env("RELOAD", server.address());
        let _window = Window(c.spawn().map_err(|e| e.to_string())?);
        reloaded(events, Duration::from_secs(20)).ok_or("the window did not open")?;
        std::thread::sleep(Duration::from_secs(5));
        for (what, edits, good) in STEPS {
            let start = Instant::now();
            println!("{what}");
            edit(&s, &copy, edits)?;
            if good {
                let said =
                    reloaded(events, Duration::from_secs(20)).ok_or("it was not reloaded")?;
                println!(
                    "  on the screen after {:.2} s: {}",
                    start.elapsed().as_secs_f64(),
                    said.join("; ")
                )
            }
            std::thread::sleep(Duration::from_secs(5))
        }
        Ok(())
    })
}

/// Changes the struct that owns Saltty's shells, and an enum in it, while a shell is running.
pub fn structs() -> Fail {
    println!("== Saltty, changed structs and enums");
    let s = Saltty::prepare()?;
    let copy = s.copy("structs")?;
    let file = copy.join("src/widget/app_shell.rs");
    let original = read(&file)?;
    let steps = struct_steps(&original)?;

    s.compile(&copy, "saltty", false)?;
    let mut names = vec![];
    for (n, (what, text, _)) in steps.iter().enumerate() {
        write(&file, text)?;
        s.compile(&copy, &format!("s{n}"), true)
            .map_err(|e| format!("{what}: {e}"))?;
        names.push(format!("s{n}"))
    }
    let o = finish(s.host(&copy, &["reload"])?.args(&names))?;
    let text = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    let mut bad = vec![];
    for (n, (what, _, survives)) in steps.iter().enumerate() {
        let want = if *survives { "alive" } else { "new" };
        let ok = text.contains(&format!("shell{n}={want}"));
        println!(
            "  headless, {what}: {}",
            if ok {
                format!("as expected, shell {want}")
            } else {
                format!("NOT {want}")
            }
        );
        if !ok {
            bad.push(format!("headless, {what}"))
        }
    }
    if !o.status.success() {
        bad.push(format!("headless: {}\n{text}", o.status))
    }

    write(&file, &original)?;
    serve(&s.session(&copy)?, |server, events| {
        let mut c = s.host(&copy, &["window"])?;
        let mut window = Window(
            c.env("RELOAD", server.address())
                .spawn()
                .map_err(|e| e.to_string())?,
        );
        let id = window.0.id().to_string();
        let shells = || {
            let o = finish(&mut command("pgrep", &["-P", &id, "sh"]));
            o.map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
        };
        reloaded(events, Duration::from_secs(20)).ok_or("the window did not open")?;
        if !wait(Duration::from_secs(5), || !shells().is_empty()) {
            return Err("no shell in the window".into());
        }
        let first = shells();
        for (what, text, survives) in &steps {
            write(&file, text)?;
            let said = reloaded(events, Duration::from_secs(20));
            // A shell that is started or ended by mistake needs a moment to show.
            std::thread::sleep(Duration::from_millis(700));
            // The old shell goes on after a restart until the window closes.
            let as_expected = || {
                if *survives {
                    shells() == first
                } else {
                    shells().len() == 2
                }
            };
            let ok = said.is_some()
                && wait(Duration::from_secs(3), as_expected)
                && matches!(window.0.try_wait(), Ok(None));
            println!(
                "  window, {what}: {}, shells {:?}, {}",
                if ok { "as expected" } else { "WRONG" },
                shells(),
                said.unwrap_or_default().join("; ")
            );
            if !ok {
                bad.push(format!("window, {what}"))
            }
        }
        Ok(())
    })?;
    if bad.is_empty() {
        Ok(())
    } else {
        Err(bad.join(", "))
    }
}
/// What each step is, the file `app_shell.rs` for it, and whether the shell survives.
fn struct_steps(original: &str) -> Fail<Vec<(&'static str, String, bool)>> {
    let with_field = |ty: &str, value: &str, shown: &str| {
        let text = sub(
            original,
            &[
                (
                    "struct SalttyShellState {\n",
                    &format!("struct SalttyShellState {{\n    extra: {ty},\n"),
                ),
                (
                    "let mut state = Self {\n",
                    &format!("let mut state = Self {{\n            extra: {value},\n"),
                ),
            ],
        )?;
        // At the beginning of `build`, so that the new code uses the field.
        let after = |from: usize, what: &str| {
            text[from..]
                .find(what)
                .map(|i| from + i + what.len())
                .ok_or(format!("`{what}` is not there"))
        };
        let at = after(
            after(
                after(0, "impl State<SalttyShell> for SalttyShellState {")?,
                "fn build(",
            )?,
            "{\n",
        )?;
        Ok::<_, String>(format!(
            "{}        eprintln!(\"[probe] {shown}\", this.extra);\n{}",
            &text[..at],
            &text[at..]
        ))
    };
    let swapped = sub(
        original,
        &[(
            "    Tab(u64),\n    /// This window, asked about because the application is quitting.\n    Window {\n        running: usize,\n    },\n",
            "    Window {\n        running: usize,\n    },\n    Tab(u64),\n",
        )],
    )?;
    let grown = sub(
        &swapped,
        &[
            (
                "enum CloseTarget {\n",
                "enum CloseTarget {\n    Everything(u64, f64),\n",
            ),
            (
                "match target {\n                        CloseTarget::Tab(tab_id) => {",
                "match target {\n                        CloseTarget::Everything(..) => {}\n                        CloseTarget::Tab(tab_id) => {",
            ),
            (
                "CloseTarget::Tab(_) => {\n                        CloseConfirmModal",
                "CloseTarget::Tab(_) | CloseTarget::Everything(..) => {\n                        CloseConfirmModal",
            ),
        ],
    )?;
    let grown = without_eq(
        &without_eq(&grown, "struct PendingClose")?,
        "enum CloseTarget",
    )?;
    let held = |fields: &str, first: &str| {
        let text = with_field("Held<f32>", "Held::default()", "{:?}")?;
        Ok::<_, String>(format!(
            "{text}\n#[derive(Debug)]\nstruct Held<T> {{ {fields} }}\nimpl Default for Held<f32> {{ fn default() -> Self {{ Held {{ {first} }} }} }}\n"
        ))
    };
    Ok(vec![
        (
            "generic struct added",
            held("inner: T", "inner: 41.5")?,
            true,
        ),
        (
            "generic struct grew",
            held("more: Vec<T>, inner: T", "more: vec![1.0], inner: 99.0")?,
            true,
        ),
        (
            "field added",
            with_field("[u64; 3]", "[7; 3]", "added {:?}")?,
            true,
        ),
        (
            "its type changed",
            with_field("String", "\"new\".to_string()", "retyped {:?}")?,
            true,
        ),
        ("field removed", original.to_owned(), true),
        ("enum variants swapped", swapped.clone(), true),
        ("variant added in front", grown, true),
        ("variant removed", swapped, false),
    ])
}
/// Takes `Eq` off a type that gets a number with a fraction.
fn without_eq(text: &str, item: &str) -> Fail<String> {
    let at = text
        .find(&format!("\n{item}"))
        .ok_or(format!("`{item}` is not there"))?;
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let derive = text[line..at].replace(", Eq)", ")").replace(", Eq,", ",");
    Ok(format!("{}{derive}{}", &text[..line], &text[at..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_named_type_loses_eq() {
        let text = "#[derive(Eq)]\nstruct A;\n#[derive(Clone, PartialEq, Eq)]\nenum B {}\n";
        assert_eq!(
            without_eq(text, "enum B").unwrap(),
            "#[derive(Eq)]\nstruct A;\n#[derive(Clone, PartialEq)]\nenum B {}\n"
        );
        assert!(without_eq(text, "enum C").is_err());
    }
}
