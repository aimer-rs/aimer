//! The document order of the texts in one session.
//!
//! Only what paints can say what comes before what, and only some of it paints: a
//! scroll view leaves the texts outside its window alone. An order read from the
//! last frame alone would know nothing about those, and a selection that reaches
//! past the fold would lose them. So the order is kept, and what a frame painted
//! only corrects it:
//!
//! - a text joins at the end, which is right when a region is built top to bottom;
//! - texts that painted in another order than the kept one trade places among
//!   themselves;
//! - a text that paints for the first time, as a row that a scroll brings in, goes
//!   next to its neighbour in that frame;
//! - a text that did not paint stays where it is.
//!
//! The rows of a list that only builds what it shows say which row they are
//! ([`aimer_widget::list_row`]), and that says more than what painted next to what:
//!
//! - they are ordered by row, so a jump to the other end of the list lands there;
//! - one that is dropped while it is selected is kept, as text without a place, for
//!   the selection to be copied whole;
//! - the text that is built when that row comes back takes over from the kept one,
//!   and with it the end of the selection that may be in it.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use aimer_widget::list_row::ListRow;

use crate::session::SelectionSlot;

/// What [`SelectionSlot::first_painted_in`] is once a text has a place in the order that
/// did not come from the frame it first painted in.
const PLACED: u64 = u64::MAX;

/// The texts that paint between two frames, compared with the kept order as they do.
///
/// Each text compares itself with the one before it, so that a frame that agrees with
/// the order, which is nearly every one, costs nothing to take in.
pub(crate) struct PaintedFrame {
    /// Which frame is being collected, from one.
    frame: Cell<u64>,
    turns: Cell<u64>,
    last_rank: Cell<u64>,
    /// Whether nothing painted that the kept order has to be corrected for.
    agrees: Cell<bool>,
}

impl Default for PaintedFrame {
    fn default() -> Self {
        Self {
            frame: Cell::new(1),
            turns: Cell::new(0),
            last_rank: Cell::new(0),
            agrees: Cell::new(true),
        }
    }
}

impl PaintedFrame {
    /// Notes that `slot` painted.
    #[inline]
    pub(crate) fn note(&self, slot: &SelectionSlot) {
        let frame = self.frame.get();
        let turn = self.turns.get() + 1;
        self.turns.set(turn);
        slot.turn.set(turn);
        slot.painted_in.set(frame);
        if slot.first_painted_in.get() == 0 {
            slot.first_painted_in.set(frame);
            // Which row it is can say that it belongs somewhere else than at the end.
            if slot.row.get().is_some() {
                self.agrees.set(false);
            }
        }
        if slot.moved_by.get() != 0 {
            self.agrees.set(false);
        }
        let rank = slot.rank.get();
        if rank < self.last_rank.replace(rank) {
            self.agrees.set(false);
        }
    }

    /// Ends the frame, and returns it if it contradicts the kept order.
    #[inline]
    pub(crate) fn finish(&self) -> Option<u64> {
        if self.turns.replace(0) == 0 {
            return None;
        }
        let frame = self.frame.get();
        self.frame.set(frame + 1);
        self.last_rank.set(0);
        (!self.agrees.replace(true)).then_some(frame)
    }
}

enum Held {
    Live(Weak<SelectionSlot>),
    /// A selected row whose element is gone. Only the order holds it.
    Kept(Rc<SelectionSlot>),
}

struct Entry {
    rank: u64,
    held: Held,
}

impl Entry {
    fn slot(&self) -> Option<Rc<SelectionSlot>> {
        match &self.held {
            Held::Live(slot) => slot.upgrade(),
            Held::Kept(slot) => Some(Rc::clone(slot)),
        }
    }
}

/// A text that took the place of one whose element is gone.
pub(crate) struct Takeover {
    pub gone: Rc<SelectionSlot>,
    pub by: Rc<SelectionSlot>,
}

/// The participants of a session, in document order.
#[derive(Default)]
pub(crate) struct DocumentOrder {
    /// Sorted by rank.
    entries: Vec<Entry>,
    /// The rank the next text to join gets, above every rank in use.
    next_rank: u64,
    /// Whether any entry may be a [`Held::Kept`] one.
    keeps: bool,
}

impl DocumentOrder {
    /// Adds a text after all the others.
    pub(crate) fn join(&mut self, slot: &Rc<SelectionSlot>) {
        // Dropping the dead only when the list would have to grow keeps building a
        // region of many texts linear.
        if self.entries.len() == self.entries.capacity() {
            self.entries.retain(|entry| match &entry.held {
                Held::Live(slot) => slot.strong_count() > 0,
                Held::Kept(_) => true,
            });
        }
        self.next_rank += 1;
        slot.rank.set(self.next_rank);
        self.entries.push(Entry {
            rank: self.next_rank,
            held: Held::Live(Rc::downgrade(slot)),
        });
    }

    /// The texts there are, first to last.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = Rc<SelectionSlot>> + '_ {
        self.entries.iter().filter_map(Entry::slot)
    }

    /// Keeps `slot`, which stands for a dropped row, at the rank it has.
    pub(crate) fn keep(&mut self, slot: Rc<SelectionSlot>) {
        let rank = slot.rank.get();
        slot.first_painted_in.set(PLACED);
        let entry = Entry {
            rank,
            held: Held::Kept(slot),
        };
        match self.entries.binary_search_by_key(&rank, |entry| entry.rank) {
            Ok(at) => self.entries[at] = entry,
            Err(at) => self.entries.insert(at, entry),
        }
        self.keeps = true;
    }

    /// Lets go of every kept row.
    pub(crate) fn forget_kept(&mut self) {
        if !std::mem::take(&mut self.keeps) {
            return;
        }
        self.entries.retain(|entry| match &entry.held {
            Held::Live(_) => true,
            Held::Kept(slot) => {
                slot.row.set(None);
                false
            }
        });
    }

    /// Takes in the texts that painted in `frame`, and returns which of them took over
    /// from a row that was gone.
    ///
    /// Only for a frame that contradicts the kept order, which [`PaintedFrame`] tells:
    /// this walks every text of the session.
    pub(crate) fn correct(&mut self, frame: u64) -> Vec<Takeover> {
        let mut painted: Vec<Rc<SelectionSlot>> =
            self.iter().filter(|slot| slot.painted_in.get() == frame).collect();
        painted.sort_by_key(|slot| slot.turn.get());
        let gone: Vec<Rc<SelectionSlot>> = self.iter().filter(|slot| slot.is_gone()).collect();
        if !gone.is_empty() {
            follow_moved_rows(&painted, &gone);
        }
        painted.iter().for_each(|slot| slot.moved_by.set(0));
        let takeovers = if gone.is_empty() { Vec::new() } else { self.take_over(frame, &painted, gone) };
        self.merge(frame, painted);
        takeovers
    }

    /// Gives the texts that `frame` painted first the places of the gone rows that they
    /// are: the same text in the same row, or else what is left in that row, which is a
    /// text that changed while it was away.
    fn take_over(
        &mut self,
        frame: u64,
        painted: &[Rc<SelectionSlot>],
        mut gone: Vec<Rc<SelectionSlot>>,
    ) -> Vec<Takeover> {
        let mut takeovers = Vec::new();
        // A list builds a few rows more than it shows, and those can be back as well.
        let built: Vec<Rc<SelectionSlot>> = self.iter().filter(|slot| slot.first_painted_in.get() == 0).collect();
        for same_text in [true, false] {
            let newcomers = painted.iter().filter(|slot| slot.first_painted_in.get() == frame);
            for by in newcomers.chain(built.iter().filter(|slot| slot.first_painted_in.get() == 0)) {
                let found = by.row.get().and_then(|row| {
                    gone.iter()
                        .position(|gone| gone.row.get() == Some(row) && (!same_text || gone.text() == by.text()))
                });
                if let Some(at) = found {
                    by.first_painted_in.set(PLACED);
                    takeovers.push(Takeover {
                        gone: gone.remove(at),
                        by: Rc::clone(by),
                    });
                }
            }
        }
        for Takeover { gone, by } in &takeovers {
            // Not a row any more, so that nothing keeps it when it is dropped.
            gone.row.set(None);
            let (from, to) = (by.rank.get(), gone.rank.get());
            self.entries.retain(|entry| entry.rank != from);
            if let Ok(at) = self.entries.binary_search_by_key(&to, |entry| entry.rank) {
                self.entries[at].held = Held::Live(Rc::downgrade(by));
            }
            by.rank.set(to);
        }
        takeovers
    }

    /// Puts the texts that `frame` painted in the order they painted in, and the rows of
    /// each list in the order of the list.
    fn merge(&mut self, frame: u64, painted: Vec<Rc<SelectionSlot>>) {
        let in_frame = |slot: &SelectionSlot| slot.painted_in.get() == frame;
        let is_new = |slot: &SelectionSlot| slot.first_painted_in.get() == frame;

        let mut merged: Vec<Rc<SelectionSlot>> = Vec::with_capacity(self.entries.len());
        let mut painted = painted.into_iter().peekable();
        for slot in self.iter() {
            if is_new(&slot) {
                continue;
            }
            if !in_frame(&slot) {
                merged.push(slot);
                continue;
            }
            // A place that belongs to a painted text goes to the next one in
            // painted order, with the new ones that painted around it.
            while let Some(new) = painted.next_if(|next| is_new(next)) {
                merged.push(new);
            }
            merged.extend(painted.next());
            while let Some(new) = painted.next_if(|next| is_new(next)) {
                merged.push(new);
            }
        }
        // Nothing this frame painted was known before.
        merged.extend(painted);

        sort_rows(&mut merged);

        // The kept ones are held by nothing else, so they stay kept.
        let kept: Vec<u64> = self
            .entries
            .iter()
            .filter(|entry| matches!(entry.held, Held::Kept(_)))
            .map(|entry| entry.rank)
            .collect();
        self.next_rank = merged.len() as u64;
        self.entries.clear();
        for (index, slot) in merged.into_iter().enumerate() {
            let rank = index as u64 + 1;
            let is_kept = kept.binary_search(&slot.rank.get()).is_ok();
            slot.rank.set(rank);
            let held = if is_kept { Held::Kept(slot) } else { Held::Live(Rc::downgrade(&slot)) };
            self.entries.push(Entry { rank, held });
        }
    }
}

/// Moves the rows that are gone along with the ones that showed, when the list got or
/// lost rows: those above the first one that shows as far as that one moved, and those
/// below the last one as far as that one did.
fn follow_moved_rows(painted: &[Rc<SelectionSlot>], gone: &[Rc<SelectionSlot>]) {
    let before = |slot: &SelectionSlot, row: ListRow| row.index as isize - slot.moved_by.get();
    for slot in gone {
        let Some(row) = slot.row.get() else {
            continue;
        };
        // One that painted for the first time was nowhere before.
        let mut shown = painted
            .iter()
            .filter(|slot| slot.first_painted_in.get() != slot.painted_in.get())
            .filter_map(|slot| slot.row.get().filter(|shown| shown.list == row.list).map(|row| (slot, row)));
        let Some(first) = shown.next() else {
            continue;
        };
        let last = shown.next_back().unwrap_or(first);
        let nearest = if row.index as isize > before(last.0, last.1) { last.0 } else { first.0 };
        let index = row.index.saturating_add_signed(nearest.moved_by.get());
        slot.row.set(Some(ListRow { index, ..row }));
    }
}

/// Orders the rows of each list by their place in it, within the places its rows have.
fn sort_rows(slots: &mut [Rc<SelectionSlot>]) {
    let mut lists: Vec<u64> = Vec::new();
    for slot in slots.iter() {
        if let Some(row) = slot.row.get()
            && lists.last() != Some(&row.list)
            && !lists.contains(&row.list)
        {
            lists.push(row.list);
        }
    }
    for list in lists {
        let index_in = |slot: &SelectionSlot| slot.row.get().filter(|row| row.list == list).map(|row| row.index);
        if slots.iter().filter_map(|slot| index_in(slot)).is_sorted() {
            continue;
        }
        let places: Vec<usize> = (0..slots.len()).filter(|at| index_in(&slots[*at]).is_some()).collect();
        let mut rows: Vec<Rc<SelectionSlot>> = places.iter().map(|at| Rc::clone(&slots[*at])).collect();
        rows.sort_by_key(|slot| index_in(slot));
        for (at, slot) in places.into_iter().zip(rows) {
            slots[at] = slot;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::{Rc, Weak};

    use aimer_events::pointer::PointerSource;
    use aimer_widget::PointerKey;
    use aimer_widget::base::{Color, WindowHandle};
    use aimer_widget::list_row::{ListId, ListRow, enter_row};

    use crate::SelectionPoint;
    use crate::selectable::{Selectable, SelectionCoordinator, TextGeometry};
    use crate::session::{SelectionSession, SelectionSlot};

    /// A document of numbered rows of which only some are built or painted.
    struct Page {
        session: Rc<SelectionSession>,
        rows: Vec<(usize, Rc<SelectionSlot>)>,
    }

    impl Page {
        fn new() -> Self {
            let window = WindowHandle::headless(winit::dpi::PhysicalSize::new(100, 100), 1.0);
            let session = SelectionSession::new(
                window,
                Rc::new(SelectionCoordinator::default()),
                Color::Rgba(51, 153, 255, 96),
            );
            Self { session, rows: Vec::new() }
        }

        fn build(&mut self, row: usize) {
            if self.rows.iter().all(|(built, _)| *built != row) {
                let nowhere: Weak<TextGeometry> = Weak::new();
                let slot = self.session.register(row.to_string(), nowhere as Weak<dyn Selectable>);
                self.rows.push((row, slot));
            }
        }

        /// Paints `rows` top to bottom, and opens the next frame.
        fn paint(&mut self, rows: impl IntoIterator<Item = usize>) {
            for row in rows {
                self.build(row);
                self.rows.iter().find(|(built, _)| *built == row).expect("just built").1.stamp();
            }
            self.session.begin_frame();
        }

        fn drop_outside(&mut self, kept: std::ops::Range<usize>) {
            self.rows.retain(|(row, _)| kept.contains(row));
        }

        fn order(&self) -> Vec<usize> {
            self.session.select_all();
            let text = self.session.selected_text();
            // The ends of a selection keep their rows alive, dropped or not.
            self.session.clear();
            text.lines().map(|row| row.parse().expect("rows are numbers")).collect()
        }
    }

    #[test]
    fn texts_that_never_painted_keep_the_order_they_were_built_in() {
        let mut page = Page::new();
        (0..6).for_each(|row| page.build(row));
        page.paint(0..2);
        assert_eq!(page.order(), [0, 1, 2, 3, 4, 5]);
        page.paint(3..5);
        assert_eq!(page.order(), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn rows_a_scroll_brings_in_above_go_above() {
        let mut page = Page::new();
        page.paint(5..8);
        page.paint(3..7);
        page.paint(0..4);
        assert_eq!(page.order(), [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn a_row_put_between_two_others_goes_between_them() {
        let mut page = Page::new();
        page.paint([0, 2, 3]);
        page.paint([0, 1, 2, 3]);
        assert_eq!(page.order(), [0, 1, 2, 3]);
    }

    #[test]
    fn rows_that_trade_places_do_so_around_the_ones_that_did_not_paint() {
        let mut page = Page::new();
        page.paint([0, 1, 2, 3, 4]);
        page.paint([3, 2, 1]);
        assert_eq!(page.order(), [0, 3, 2, 1, 4]);
    }

    /// Scrolls windowed lists about at random: rows are built when they come into
    /// view, and dropped some time after they left it. The order must be that of the
    /// document after every frame.
    #[test]
    fn any_scroll_of_a_windowed_list_keeps_the_document_order() {
        for seed in 1..=40u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut random = move |bound: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % bound as u64) as usize
            };
            let mut page = Page::new();
            let mut top = 40;
            for step in 0..200 {
                let height = 4 + random(8);
                // Never further than a window, so that a frame shares a row with
                // the one before it: a jump to rows nothing connects to what is
                // known says nothing about where they belong.
                let travel = random(7) as isize - 3;
                top = (top as isize + travel).clamp(0, 80) as usize;
                page.paint(top..top + height);
                if random(4) == 0 {
                    page.drop_outside(top.saturating_sub(random(10))..top + height + random(10));
                }
                let order = page.order();
                assert!(order.is_sorted(), "seed {seed}, step {step}: {order:?}");
                assert_eq!(order.len(), page.rows.len(), "seed {seed}, step {step}");
            }
        }
    }

    /// A windowed list: only the rows it shows have an element, and each says which row
    /// it is.
    struct List {
        session: Rc<SelectionSession>,
        id: ListId,
        texts: Vec<String>,
        rows: Vec<(usize, Rc<SelectionSlot>, Rc<TextGeometry>)>,
    }

    impl List {
        fn new(texts: Vec<String>) -> Self {
            let page = Page::new();
            Self {
                session: page.session,
                id: ListId::default(),
                texts,
                rows: Vec::new(),
            }
        }

        /// Shows `rows`, dropping what is further than `margin` from them.
        fn show(&mut self, rows: std::ops::Range<usize>, margin: usize) {
            let kept = rows.start.saturating_sub(margin)..rows.end + margin;
            self.rows.retain(|(row, ..)| kept.contains(row));
            // Built and not updated, as the overscan of a list is.
            let spare = rows.end..(rows.end + margin.min(4)).min(self.texts.len());
            for index in rows.clone().chain(spare) {
                let _row = enter_row(ListRow {
                    list: self.id.get(),
                    index,
                });
                if self.rows.iter().all(|(built, ..)| *built != index) {
                    let geometry = Rc::new(TextGeometry::new(self.session.window().clone()));
                    let slot = self
                        .session
                        .register(self.texts[index].clone(), Rc::downgrade(&geometry) as Weak<dyn Selectable>);
                    self.rows.push((index, slot, geometry));
                }
                if rows.contains(&index) {
                    self.slot(index).stamp();
                }
            }
            self.session.begin_frame();
        }

        fn slot(&self, row: usize) -> &Rc<SelectionSlot> {
            &self.rows.iter().find(|(built, ..)| *built == row).expect("the row is built").1
        }

        /// Selects from the second character of `from` to the first of `to`, scrolling
        /// from one to the other a row at a time.
        fn select(&mut self, from: usize, to: usize) {
            let finger = PointerKey::new(PointerSource::Touch, 0);
            self.show(from..from + 3, 0);
            self.session.begin(SelectionPoint::new(Rc::clone(self.slot(from)), 1), finger);
            for row in from..=to {
                self.show(row..(row + 3).min(self.texts.len()), 0);
                let end = SelectionPoint::new(Rc::clone(self.slot(row)), 1);
                assert!(self.session.state.borrow_mut().update(end, finger));
            }
            self.session.end(finger);
        }

        fn expected(&self, from: usize, to: usize) -> String {
            let mut rows: Vec<&str> = self.texts[from..=to].iter().map(String::as_str).collect();
            let last = rows.len() - 1;
            rows[last] = &rows[last][..1];
            rows[0] = &rows[0][1..];
            rows.join("\n")
        }
    }

    #[test]
    fn a_selected_row_that_was_dropped_is_still_copied_and_an_end_finds_its_row_again() {
        let mut list = List::new((0..60).map(|row| format!("row {row}")).collect());
        list.select(5, 12);
        assert_eq!(list.session.selected_text(), list.expected(5, 12), "dropped on the way");
        list.show(50..55, 0);
        assert_eq!(list.session.selected_text(), list.expected(5, 12), "all of it dropped");
        list.show(4..8, 0);
        assert_eq!(list.session.selected_text(), list.expected(5, 12), "nothing twice");
        assert_eq!(list.slot(5).selected_range(), Some(1..5), "the end is in the new text of its row");
        assert_eq!(list.slot(7).selected_range(), Some(0..5));
        assert_eq!(list.slot(4).selected_range(), None);
    }

    #[test]
    fn rows_that_say_the_same_are_told_apart() {
        let mut list = List::new(vec!["same".to_owned(); 40]);
        list.select(5, 12);
        list.show(30..33, 0);
        list.show(10..14, 0);
        assert_eq!(list.session.selected_text(), list.expected(5, 12));
        assert_eq!(list.slot(12).selected_range(), Some(0..1));
        assert_eq!(list.slot(13).selected_range(), None);
    }

    #[test]
    fn a_row_that_changed_while_it_was_away_replaces_what_it_was() {
        let mut list = List::new((0..60).map(|row| format!("row {row}")).collect());
        list.select(5, 12);
        list.show(50..55, 0);
        list.texts[7] = "edited".to_owned();
        list.texts[12] = "\u{1F600}".to_owned();
        list.show(6..14, 0);
        let text = list.session.selected_text();
        assert!(text.contains("edited") && !text.contains("row 7"), "{text:?}");
        assert_eq!(list.slot(12).selected_range(), Some(0..0), "not inside a character");
    }

    #[test]
    fn rows_put_above_move_the_dropped_ones_too() {
        let mut list = List::new((0..60).map(|row| format!("row {row}")).collect());
        list.select(5, 12);
        // The three rows on screen are the same elements, two further down.
        list.texts.splice(0..0, ["new a".to_owned(), "new b".to_owned()]);
        list.rows.iter_mut().for_each(|(row, ..)| *row += 2);
        list.show(14..17, 0);
        list.show(6..16, 0);
        assert_eq!(list.session.selected_text(), list.expected(7, 14));
    }

    #[test]
    fn a_selection_that_is_gone_keeps_no_rows() {
        let mut list = List::new((0..60).map(|row| format!("row {row}")).collect());
        list.select(5, 12);
        list.show(50..55, 0);
        list.session.clear();
        list.show(50..55, 0);
        list.session.select_all();
        assert_eq!(list.session.selected_text().lines().count(), 5);
    }

    /// Whatever the list shows next, near or far, the selection copies the same text and
    /// every row on screen knows its part of it.
    #[test]
    fn any_scroll_of_a_list_leaves_its_selection_whole() {
        for seed in 1..=40u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut random = move |bound: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % bound as u64) as usize
            };
            const ROWS: usize = 90;
            // Few different texts, so that most rows have a twin near them.
            let mut list = List::new((0..ROWS).map(|_| format!("text {}", random(4))).collect());
            let from = random(60);
            let to = from + 1 + random(25);
            list.select(from, to);
            let expected = list.expected(from, to);
            let mut top = to;
            for step in 0..120 {
                top = match random(5) {
                    0 => random(ROWS - 12),
                    _ => (top + random(7)).saturating_sub(3).min(ROWS - 12),
                };
                let rows = top..top + 3 + random(8);
                list.show(rows.clone(), random(6));
                assert_eq!(list.session.selected_text(), expected, "seed {seed}, step {step}");
                for row in rows {
                    let selected = list.slot(row).selected_range();
                    let whole = Some(0..6);
                    let right = match row {
                        _ if row < from || row > to => None,
                        _ if row == from => Some(1..6),
                        _ if row == to => Some(0..1),
                        _ => whole,
                    };
                    assert_eq!(selected, right, "seed {seed}, step {step}, row {row} of {from}..{to}");
                }
            }
        }
    }
}
