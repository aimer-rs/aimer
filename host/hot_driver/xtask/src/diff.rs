//! Compares two bytecode files item by item, whatever order they are in.
use crate::tools::Fail;
use bc::{Module, Ser, unseal};
use std::collections::BTreeMap;
use std::path::Path;

pub struct Diff {
    /// One line for each item that is not the same in both.
    pub lines: Vec<String>,
    /// How many items the first file has.
    pub items: usize,
}
type Items = BTreeMap<String, Vec<u8>>;

fn items(file: &Path) -> Fail<Items> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let m = Module::r(
        &mut unseal(&bytes)
            .map_err(|e| format!("{}: {e}", file.display()))?
            .1,
    );
    let mut out = Items::new();
    fn put<T: Ser>(out: &mut Items, all: &[T], name: impl Fn(&T) -> String) -> Fail {
        for x in all {
            let mut b = vec![];
            x.w(&mut b);
            if out.insert(name(x), b).is_some() {
                return Err(format!("{} is listed twice", name(x)));
            }
        }
        Ok(())
    }
    put(&mut out, &m.funcs, |f| format!("fn {}", f.name))?;
    put(&mut out, &m.datas, |d| format!("data {}", d.name))?;
    put(&mut out, &m.dyns, |d| format!("dyn {}", d.name))?;
    put(&mut out, &m.thunks, |t| format!("entry {}", t.func))?;
    put(&mut out, &m.tails, |t| format!("tail {}", t.0))?;
    put(&mut out, &m.types, |t| format!("type {}", t.0))?;
    Ok(out)
}
pub fn files(a: &Path, b: &Path) -> Fail<Diff> {
    Ok(compare(&items(a)?, &items(b)?))
}
fn compare(a: &Items, b: &Items) -> Diff {
    let mut lines = vec![];
    for (k, v) in a {
        match b.get(k) {
            None => lines.push(format!("only in the first:  {k}")),
            Some(w) if w != v => lines.push(format!("different:          {k}")),
            _ => {}
        }
    }
    lines.extend(
        b.keys()
            .filter(|k| !a.contains_key(*k))
            .map(|k| format!("only in the second: {k}")),
    );
    Diff {
        lines,
        items: a.len(),
    }
}
pub fn print(a: &str, b: &str, all: bool) -> Fail {
    let d = files(Path::new(a), Path::new(b))?;
    for l in d.lines.iter().take(if all { usize::MAX } else { 12 }) {
        println!("{}", l.chars().take(260).collect::<String>())
    }
    println!("{} items, {} differences", d.items, d.lines.len());
    if d.lines.is_empty() {
        Ok(())
    } else {
        Err("the modules differ".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_difference_has_its_line() {
        let items = |x: &[(&str, u8)]| {
            x.iter()
                .map(|(k, v)| (k.to_string(), vec![*v]))
                .collect::<Items>()
        };
        let d = compare(
            &items(&[("a", 1), ("b", 1), ("c", 1)]),
            &items(&[("b", 2), ("c", 1), ("d", 1)]),
        );
        assert_eq!(
            d.lines,
            [
                "only in the first:  a",
                "different:          b",
                "only in the second: d"
            ]
        );
        assert_eq!(d.items, 3);
    }
}
