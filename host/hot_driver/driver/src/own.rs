//! Which crates are the user's: the one being compiled, and the members of its workspace that are interpreted too.
//!
//! Such a member is compiled to metadata first, by this driver with `ABC_METADATA`, and with the code of all its
//! functions in there. The app is then compiled against that instead of the library cargo made. All these files are in
//! the directory `ABC_OWN`, which is how they are recognised. No symbol of a member is in the table of natives, so
//! every call of one leads to its code.
//!
//! What is lowered from a member can change as the app's own code can. Two things are left to the app alone. A struct
//! of a member has no tail (see `tail`), because the values of a member's statics are computed when the member is
//! compiled, with rustc's layouts. And `reuse` starts over when a member is another one than before, instead of looking
//! for the functions that are.
use rustc_middle::ty::{self, TyCtxt};
use rustc_span::def_id::{CrateNum, LOCAL_CRATE};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static DIRECTORY: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    let d = std::env::var_os("ABC_OWN").filter(|d| !d.is_empty())?;
    std::fs::canonicalize(d).ok()
});
/// Whether a file is what a member was compiled to.
pub fn file(f: &Path) -> bool {
    DIRECTORY
        .as_ref()
        .is_some_and(|d| f.parent().and_then(|p| std::fs::canonicalize(p).ok()).as_ref() == Some(d))
}
pub fn krate(tcx: TyCtxt<'_>, k: CrateNum) -> bool {
    if k == LOCAL_CRATE {
        return true;
    }
    if DIRECTORY.is_none() {
        return false;
    }
    thread_local!(static KNOWN: std::cell::RefCell<bc::HashMap<CrateNum, bool>> = Default::default());
    if let Some(r) = KNOWN.with_borrow(|m| m.get(&k).copied()) {
        return r;
    }
    let r = tcx.used_crate_source(k).rmeta.as_ref().is_some_and(|f| file(f));
    KNOWN.with_borrow_mut(|m| m.insert(k, r));
    r
}
/// Whether an item is defined in one of the user's crates.
pub fn has(d: rustc_public::DefId) -> bool {
    ty::tls::with(|tcx| krate(tcx, rustc_public::rustc_internal::internal(tcx, d).krate))
}
/// One number for all members, which is another one after any edit of their source.
pub fn members(tcx: TyCtxt<'_>) -> u64 {
    tcx.crates(())
        .iter()
        .filter(|k| krate(tcx, **k))
        .map(|k| bc::fnv(bc::FNV, format!("{} {}", tcx.crate_name(*k), tcx.crate_hash(*k)).as_bytes()))
        .fold(0, u64::wrapping_add)
}
/// The arguments that make rustc write a crate's metadata with all its code to `file`.
pub fn metadata_arguments(file: &str) -> [String; 4] {
    [
        format!("--emit=metadata={file}"),
        // Cargo compiled the same crate, which must not be taken for this one.
        "-Cmetadata=aimer-hot".into(),
        "-Zalways-encode-mir".into(),
        "-Zinline-mir=no".into(),
    ]
}
