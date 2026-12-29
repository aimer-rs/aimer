//! Checks that builds with the caches equal builds without them, across edits a cache could easily get wrong.
use crate::diff;
use crate::saltty::Saltty;
use crate::tools::{Fail, at_once, finish, read, sub, write};
use aimer_hot_build::Output;
use std::path::PathBuf;

/// Code that is added to Saltty and then edited.
const PROBE: &str = include_str!("probe.txt");
enum Text {
    /// Saltty as it is.
    Original,
    /// With the probe, after these replacements in it.
    Probe(&'static [(&'static str, &'static str)]),
    /// With the probe, and everything two lines further down.
    Moved,
}
/// What each edit is, its result, and whether it leaves every definition alone, so that most kept code must be used
/// again.
const EDITS: [(&str, Text, bool); 41] = [
    ("new code", Text::Probe(&[]), false),
    ("nothing changed", Text::Probe(&[]), true),
    ("lines moved", Text::Moved, true),
    (
        "body changed",
        Text::Probe(&[("self.0 -= 1; Some", "self.0 -= 1; let _ = 5; Some")]),
        true,
    ),
    (
        "hidden type of a function",
        Text::Probe(&[(
            "(0..4u32).map(|x| x + 1)",
            "(0..4u32).filter(|x| *x != 2).chain(9..11)",
        )]),
        true,
    ),
    (
        "hidden closure captures more",
        Text::Probe(&[(
            "(0..4u32).map(|x| x + 1)",
            "{ let k = 3u64; (0..4u32).map(move |x| x + k as u32) }",
        )]),
        true,
    ),
    (
        "hidden type of a trait method",
        Text::Probe(&[(
            "+ 'static { self.0 } }",
            r#"+ 'static { vec![Some((self.0, String::from("x")))] } }"#,
        )]),
        true,
    ),
    (
        "closure captures more",
        Text::Probe(&[
            ("move |x| x + p)", "move |x| x + p + q.len() as u32)"),
            ("{hid}{}{q}{}", "{hid}{}{}"),
        ]),
        true,
    ),
    (
        "async holds more",
        Text::Probe(&[(
            "let a = part(n).await; a +",
            "let a = part(n).await; let b = [a; 9]; let c = part(b[2]).await; a + b[3] + c +",
        )]),
        true,
    ),
    (
        "inner async holds more",
        Text::Probe(&[(
            "part(n: u8) -> u8 { n }",
            "part(n: u8) -> u8 { let k = [n; 40]; std::future::ready(()).await; k[7] }",
        )]),
        true,
    ),
    (
        "body only libraries reach",
        Text::Probe(&[(
            "{ helper(&self.0) == helper(&o.0) }",
            "{ let _n = 1; helper(&o.0) == helper(&self.0) }",
        )]),
        true,
    ),
    (
        "helper of it has a new signature",
        Text::Probe(&[(
            "fn helper<T: Clone>(t: &T) -> T { t.clone() }",
            "fn helper<T: Clone>(t: &T) -> Vec<T> { vec![t.clone()] }",
        )]),
        true,
    ),
    (
        "function behind a constant",
        Text::Probe(&[(
            "fn pick(x: u8) -> u8 { x + 1 }",
            "fn pick(x: u8) -> u8 { x + 2 }",
        )]),
        true,
    ),
    (
        "caller location wanted",
        Text::Probe(&[("fn pick(x", "#[track_caller] fn pick(x")]),
        true,
    ),
    (
        "code removed",
        Text::Probe(&[
            ("hid.push(hidden()); ", ""),
            ("order.sort_by_key(|w| w.0[0]);", "order.reverse();"),
        ]),
        true,
    ),
    (
        "method hides one of a trait",
        Text::Probe(&[("/*INHERENT*/", "fn tell(&self) -> u8 { 2 }")]),
        true,
    ),
    (
        "constant inside of a body",
        Text::Probe(&[("() + 3 }", "() + 4 }")]),
        true,
    ),
    (
        "generic behind generic ones",
        Text::Probe(&[("{ n + std::mem", "{ n * 2 + std::mem")]),
        true,
    ),
    (
        "async block in a generic one",
        Text::Probe(&[("let x = t; x", "let x = t; let y = [x; 2]; y[1]")]),
        true,
    ),
    (
        "space in an async block",
        Text::Probe(&[("let x = t; x", "let  x = t; x")]),
        true,
    ),
    (
        "async given by name holds more",
        Text::Probe(&[("async fn whole(n: u8) -> u8 {", "async fn whole(n: u8) -> u8 { let k = [n; 90]; part(k[8]).await; let n = k[7];")]),
        true,
    ),
    (
        "async nobody else sees holds more",
        Text::Probe(&[("let k = 1u8;", "let k = 1u64;")]),
        true,
    ),
    (
        "async starts with something else",
        Text::Probe(&[("part(1).await; s.len()", "let _n = std::hint::black_box(1u32); part(1).await; s.len()")]),
        true,
    ),
    (
        "async ends with something else",
        Text::Probe(&[("part(1).await; s.len()", "part(1).await; drop(s); 1")]),
        true,
    ),
    (
        "closure in a generic one",
        Text::Probe(&[("|_| 1usize", "|_| 2usize")]),
        true,
    ),
    (
        "closure of a constant",
        Text::Probe(&[("x.wrapping_add(1)", "x.wrapping_add(2)")]),
        true,
    ),
    (
        "value of a static",
        Text::Probe(&[("[1, 2, 3]", "[1, 2, 4]")]),
        true,
    ),
    (
        "static names another function",
        Text::Probe(&[("u8 = twice", "u8 = pick")]),
        true,
    ),
    (
        "start of a thread-local",
        Text::Probe(&[("Cell::new(22)", "Cell::new(23)")]),
        // The macro makes a constant of it.
        false,
    ),
    (
        "dyn method wants its caller",
        Text::Probe(&[("fn tell(&self) -> u8 { 1 }", "#[track_caller] fn tell(&self) -> u8 { 1 }")]),
        false,
    ),
    (
        "constant names another function",
        Text::Probe(&[
            ("u8 = pick;", "u8 = other;"),
            (
                "fn pick(x",
                "fn other(x: u8) -> u8 { x } #[allow(dead_code)] fn pick(x",
            ),
        ]),
        false,
    ),
    (
        "const function changed",
        Text::Probe(&[("fn width() -> usize { 2 }", "fn width() -> usize { 40 }")]),
        false,
    ),
    (
        "constant changed",
        Text::Probe(&[("const N: usize = 7;", "const N: usize = 8;")]),
        false,
    ),
    (
        "default method overridden",
        Text::Probe(&[(
            "/*HINT*/",
            "fn size_hint(&self) -> (usize, Option<usize>) { (self.0 as usize, None) }",
        )]),
        false,
    ),
    (
        "Drop impl added",
        Text::Probe(&[(
            "/*DROP*/",
            "impl Drop for Guard { fn drop(&mut self) { self.0 = 9 } }",
        )]),
        false,
    ),
    (
        "trait constant changed",
        Text::Probe(&[("/*SIDES*/", "const SIDES: usize = 5;")]),
        false,
    ),
    (
        "field added",
        Text::Probe(&[
            (
                "pub struct Guard(pub u8);",
                "pub struct Guard(pub u8, pub std::rc::Rc<Steps>);",
            ),
            ("Guard(1)", "Guard(1, std::rc::Rc::new(Steps(1)))"),
            ("Guard(2)", "Guard(2, std::rc::Rc::new(Steps(2)))"),
        ]),
        false,
    ),
    (
        "body changed after that",
        Text::Probe(&[
            (
                "pub struct Guard(pub u8);",
                "pub struct Guard(pub u8, pub std::rc::Rc<Steps>);",
            ),
            ("Guard(1)", "Guard(1, std::rc::Rc::new(Steps(1)))"),
            ("Guard(2)", "Guard(2, std::rc::Rc::new(Steps(2)))"),
            ("self.0 -= 1; Some", "self.0 -= 1; let _ = 5; Some"),
        ]),
        true,
    ),
    ("field removed", Text::Probe(&[]), false),
    (
        "body changed after removal",
        Text::Probe(&[("self.0 -= 1; Some", "self.0 -= 1; let _ = 5; Some")]),
        true,
    ),
    ("original again", Text::Original, false),
];
impl Text {
    fn write(&self, original: &str) -> Fail<String> {
        Ok(match self {
            Text::Original => original.to_owned(),
            Text::Probe(edits) => original.to_owned() + &sub(PROBE, edits)?,
            Text::Moved => format!("// a comment\n\n{original}{PROBE}"),
        })
    }
}

pub fn run() -> Fail {
    println!("== Saltty, with and without caches");
    let s = Saltty::prepare()?;
    // Each has its own copy and cache.
    at_once(&[("fresh", false), ("patch", true)], |(name, patch)| {
        edits(&s, name, *patch)
    })
}
fn edits(s: &Saltty, mode: &str, patch: bool) -> Fail {
    let copy = s.copy(&format!("cache_{mode}"))?;
    let file = copy.join("src/terminal/mod.rs");
    let original = read(&file)?;
    let of = |kind: &str, name: &str| s.package.out(&format!("{name}_{mode}_{kind}"));
    for f in ["cached", "plain"]
        .map(|k| of(k, "layouts"))
        .into_iter()
        .chain([of("cached", "cache"), of("cached", "cache.types")])
    {
        let _ = std::fs::remove_file(f);
    }
    let mut bad = vec![];
    for (what, text, same) in EDITS {
        write(&file, &text.write(&original)?)?;
        let compile = |kind: &str, cache: Option<PathBuf>| {
            let to = Output {
                module: of(kind, "module"),
                layouts: Some(of(kind, "layouts")),
                cache,
                patch,
            };
            let _ = std::fs::remove_file(&to.module);
            let app = s.app(&copy, &format!("cache_{mode}_{kind}"))?;
            let o = finish(
                s.package
                    .compiler
                    .command_for(&app, &to)
                    .env("ABC_VERBOSE", "1"),
            )?;
            let said = String::from_utf8_lossy(&o.stderr).into_owned();
            if o.status.success() {
                Ok((to.module, said))
            } else {
                Err(format!("{mode}, {what}: did not compile\n{said}"))
            }
        };
        let (a, b) = std::thread::scope(|t| {
            let plain = t.spawn(|| compile("plain", None));
            (
                compile("cached", Some(of("cached", "cache"))),
                plain.join().expect("compiling does not panic"),
            )
        });
        let ((cached, said), (plain, said_plain)) = (a?, b?);
        let diff = diff::files(&plain, &cached)?;
        // Leftovers of code that is gone may stay in the lists of types and entry points. Nothing else may differ.
        let left_over = |l: &&String| {
            ["tail", "type", "entry"]
                .iter()
                .any(|k| l.starts_with(&format!("only in the second: {k} ")))
        };
        let wrong: Vec<&String> = diff.lines.iter().filter(|l| !left_over(l)).collect();
        let kept = number_before(&said, " kept")
            .ok_or_else(|| format!("the driver did not say what it kept:\n{said}"))?;
        let mut problems = vec![];
        if !wrong.is_empty() {
            problems.push("DIFFERENT")
        }
        // Most of the program is the same after an edit. A sixth of it is what can be kept without a look at the cache.
        let all = ["functions", "cached", "kept"].map(|w| number_before(&said, &format!(" {w}")).unwrap_or(0));
        if same && kept * 6 < all.iter().sum() {
            problems.push("KEPT TOO LITTLE")
        }
        // `own functions: 5 of 2000` says how many of the crate's were lowered. None is in the library caches.
        let lowered = number_before(&said, " of ").unwrap_or(usize::MAX);
        let own = number_before(&said, ", kept ones lowered again").unwrap_or(0);
        if same && lowered.saturating_mul(3) > own {
            problems.push("LOWERED TOO MUCH")
        }
        if said.contains("without the layouts") || said_plain.contains("without the layouts") {
            problems.push("LOST THE LAYOUTS")
        }
        if said.contains("lowering everything") {
            problems.push("HAD TO START OVER")
        }
        let verdict = if problems.is_empty() {
            "ok".into()
        } else {
            problems.join(", ")
        };
        println!(
            "  {mode} {what:33} {verdict}, {} left over, {kept} kept, {lowered} of {own} own ones lowered",
            diff.lines.len() - wrong.len()
        );
        for l in wrong.iter().take(6) {
            println!("    {}", l.chars().take(300).collect::<String>())
        }
        if !problems.is_empty() {
            bad.push(format!("{mode}, {what}"))
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(bad.join("; "))
    }
}
/// The number in front of the first `word` that has one.
fn number_before(text: &str, word: &str) -> Option<usize> {
    let number = |at: usize| {
        text[..at]
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    };
    text.match_indices(word).find_map(|(at, _)| number(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_edit_applies_to_the_probe() {
        for (what, text, _) in EDITS {
            text.write("").unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
    #[test]
    fn a_number_is_read_backwards() {
        assert_eq!(
            number_before("12 new, kept 5, 7100 kept, 3 kept", " kept"),
            Some(7100)
        );
        assert_eq!(number_before("none kept", " kept"), None);
        assert_eq!(number_before("", " kept"), None);
    }
}
