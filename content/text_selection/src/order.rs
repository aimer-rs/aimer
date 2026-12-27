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

use std::cell::Cell;
use std::rc::{Rc, Weak};

use crate::session::SelectionSlot;

/// The texts that paint between two frames, compared with the kept order as they do.
///
/// Each text compares itself with the one before it, so that a frame that agrees with
/// the order, which is nearly every one, costs nothing to take in.
pub(crate) struct PaintedFrame {
    /// Which frame is being collected, from one.
    frame: Cell<u64>,
    turns: Cell<u64>,
    last_rank: Cell<u64>,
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

/// The participants of a session, in document order.
#[derive(Default)]
pub(crate) struct DocumentOrder {
    slots: Vec<Weak<SelectionSlot>>,
    /// The rank the next text to join gets, above every rank in use.
    next_rank: u64,
}

impl DocumentOrder {
    /// Adds a text after all the others.
    pub(crate) fn join(&mut self, slot: &Rc<SelectionSlot>) {
        // Dropping the dead only when the list would have to grow keeps building a
        // region of many texts linear.
        if self.slots.len() == self.slots.capacity() {
            self.slots.retain(|slot| slot.strong_count() > 0);
        }
        self.next_rank += 1;
        slot.rank.set(self.next_rank);
        self.slots.push(Rc::downgrade(slot));
    }

    /// The live texts, first to last.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = Rc<SelectionSlot>> + '_ {
        self.slots.iter().filter_map(Weak::upgrade)
    }

    /// Puts the texts that painted in `frame` in the order they painted in.
    ///
    /// Only for a frame that contradicts the kept order, which [`PaintedFrame`] tells:
    /// this walks every text of the session.
    pub(crate) fn merge_frame(&mut self, frame: u64) {
        let in_frame = |slot: &SelectionSlot| slot.painted_in.get() == frame;
        let is_new = |slot: &SelectionSlot| slot.first_painted_in.get() == frame;
        let mut painted: Vec<Rc<SelectionSlot>> = self.iter().filter(|slot| in_frame(slot)).collect();
        painted.sort_by_key(|slot| slot.turn.get());

        let mut merged: Vec<Rc<SelectionSlot>> = Vec::with_capacity(self.slots.len());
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

        self.next_rank = merged.len() as u64;
        self.slots.clear();
        for (index, slot) in merged.iter().enumerate() {
            slot.rank.set(index as u64 + 1);
            self.slots.push(Rc::downgrade(slot));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::{Rc, Weak};

    use aimer_widget::base::{Color, WindowHandle};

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
}
