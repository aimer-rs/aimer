use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

/// Notices edits in directories by looking at them.
pub struct Watch {
    places: Vec<PathBuf>,
    seen: u64,
}
impl Watch {
    /// Begins with the files as they are now. A place may also be a single file.
    pub fn new(places: Vec<PathBuf>) -> Watch {
        let seen = look(&places);
        Watch { places, seen }
    }
    /// Whether a file was written, added, removed or renamed since the last call.
    pub fn changed(&mut self) -> bool {
        let now = look(&self.places);
        std::mem::replace(&mut self.seen, now) != now
    }
}
/// One number for the state of all files in `places`.
pub(crate) fn look(places: &[PathBuf]) -> u64 {
    let mut h = DefaultHasher::new();
    for p in places {
        add(p, &mut h)
    }
    h.finish()
}
fn add(path: &Path, h: &mut DefaultHasher) {
    let Ok(about) = path.metadata() else { return };
    if !about.is_dir() {
        (path, about.len(), about.modified().ok()).hash(h);
        return;
    }
    let mut inside: Vec<PathBuf> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    // Editors put their temporary files behind a dot.
    inside.retain(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')));
    inside.sort();
    for p in inside {
        add(&p, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{create_dir, remove_file, rename, write};

    #[test]
    fn notices_every_kind_of_edit_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = |n: &str| dir.path().join(n);
        write(file("a.rs"), "1").unwrap();
        create_dir(file("sub")).unwrap();
        let mut watch = Watch::new(vec![dir.path().into()]);
        assert!(!watch.changed());
        let edits: [(&str, &dyn Fn()); 5] = [
            ("written", &|| write(file("a.rs"), "22").unwrap()),
            ("added", &|| write(file("sub/b.rs"), "").unwrap()),
            ("renamed", &|| rename(file("a.rs"), file("c.rs")).unwrap()),
            ("removed", &|| remove_file(file("sub/b.rs")).unwrap()),
            ("written again", &|| write(file("c.rs"), "333").unwrap()),
        ];
        for (what, edit) in edits {
            edit();
            assert!(watch.changed(), "{what}");
            assert!(!watch.changed(), "{what}");
        }
        write(file(".a.rs.swp"), "x").unwrap();
        assert!(!watch.changed(), "a hidden file");
    }
}
