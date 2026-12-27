//! Which row of a windowed list is updating now.
//!
//! A list that only builds the rows it shows drops the others, elements and all, and
//! builds them again when they come back. Something that outlives the elements, such
//! as a selection that reaches past the fold, has to know that the text it now meets
//! is the one it knew. The list says so: it brackets the update of each of its rows
//! with [`enter_row`], and whatever updates inside asks [`current_row`].
//!
//! A row is named by its place in the list, which is how a list identifies it too.

use std::cell::Cell;

/// A row of a windowed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListRow {
    /// The list, for as long as it is mounted; see [`ListId`].
    pub list: u64,
    /// The place of the row in it.
    pub index: usize,
}

aimer_tls::thread_local! {
    static ROW: Cell<Option<ListRow>> = const { Cell::new(None) };
    static NEXT_LIST: Cell<u64> = const { Cell::new(1) };
}

/// The name of a windowed list, taken when it is first asked for.
///
/// An element that replaces the one of the same list [`adopt`](Self::adopt)s it.
#[derive(Debug, Default)]
pub struct ListId(Cell<u64>);

impl ListId {
    /// The name.
    #[inline]
    pub fn get(&self) -> u64 {
        if self.0.get() == 0 {
            self.0.set(NEXT_LIST.replace(NEXT_LIST.get() + 1));
        }
        self.0.get()
    }

    /// Takes the name of the list that this one replaces.
    #[inline]
    pub fn adopt(&self, old: &Self) {
        self.0.set(old.0.get());
    }
}

/// Leaves the row [`enter_row`] entered when dropped.
#[must_use = "the row is left as soon as the guard is dropped"]
pub struct RowGuard(Option<ListRow>);

impl Drop for RowGuard {
    #[inline]
    fn drop(&mut self) {
        ROW.set(self.0);
    }
}

/// Names the row that updates for as long as the guard lives.
#[inline]
pub fn enter_row(row: ListRow) -> RowGuard {
    RowGuard(ROW.replace(Some(row)))
}

/// The innermost row of a windowed list around whatever is updating now.
#[inline]
pub fn current_row() -> Option<ListRow> {
    ROW.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_innermost_row_is_the_current_one_and_leaving_it_returns_to_the_outer() {
        let (outer, inner) = (ListRow { list: 1, index: 4 }, ListRow { list: 2, index: 0 });
        assert_eq!(current_row(), None);
        let first = enter_row(outer);
        {
            let _second = enter_row(inner);
            assert_eq!(current_row(), Some(inner));
        }
        assert_eq!(current_row(), Some(outer));
        drop(first);
        assert_eq!(current_row(), None);
    }

    #[test]
    fn lists_have_names_of_their_own_and_a_replacement_takes_the_name() {
        let (one, other, replacement) = (ListId::default(), ListId::default(), ListId::default());
        assert_ne!(one.get(), other.get());
        replacement.adopt(&one);
        assert_eq!(replacement.get(), one.get());
    }
}
