//! Scroll anchoring: keeping what a viewport shows still while content above it
//! changes size.
//!
//! A lazily laid out list predicts the size of rows it has not painted and
//! corrects the prediction when it paints them. Correcting a row that lies above
//! the viewport moves every row after it — the ones on screen included — by the
//! difference, so a viewport that keeps its offset would show its content jump.
//! The viewport instead moves its offset by the same amount, which is what this
//! module carries from the layout that corrected a row to the viewport above it.
//!
//! While a viewport lays out or updates its content it opens an anchor with
//! [`with_scroll_anchor`]. Content that corrects a size asks
//! [`scroll_anchor_line`] where the top of the viewport is, and reports what
//! moved with [`shift_scroll_anchor`]; the viewport receives the sum. Anchors
//! nest with viewports: content always answers to the innermost one.
//!
//! The same anchor carries a viewport's position by content rather than by
//! pixels. Content reports the item the line falls in with
//! [`report_scroll_anchor_item`], which a viewport remembers along with its
//! offset; a viewport built again hands that item back through
//! [`scroll_anchor_frame`], and content that finds it with
//! [`take_scroll_anchor_restore`] moves the viewport so the item is where it
//! was, whatever its prediction says about the items above.
//!
//! The line is handed down as a distance from the start of the visible
//! rectangle the viewport gives its content. Elements between the viewport and
//! the content translate that rectangle into their children's coordinates and
//! never clip it, so the distance holds at any depth without each of them
//! carrying the line.

use std::cell::RefCell;

/// The axis of a scroll anchor.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorAxis {
    Horizontal,
    Vertical,
}

/// An item of the content and how far past its start the viewport begins, in
/// the content's pixels along the viewport's axis.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorItem {
    pub index: usize,
    pub into: f32,
}

/// What content reported to a viewport during [`scroll_anchor_frame`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AnchorReport {
    /// How far content above the viewport moved: positive when it grew, and the
    /// viewport moves its offset toward the end by that much.
    pub shift: f32,
    /// The item the viewport began in, as the first content that holds the
    /// line reported it.
    pub item: Option<AnchorItem>,
    /// Whether content took the item the viewport asked to be restored.
    pub restored: bool,
}

#[derive(Clone, Copy)]
struct Anchor {
    /// `None` for a viewport that keeps its own offset and must not be moved.
    axis: Option<AnchorAxis>,
    /// How far past the start of the visible rectangle the viewport begins.
    margin: f32,
    /// The item to bring back to the line, until content takes it.
    restore: Option<AnchorItem>,
    report: AnchorReport,
}

aimer_tls::thread_local! {
    static ANCHORS: RefCell<Vec<Anchor>> = const { RefCell::new(Vec::new()) };
}

/// Runs `layout`, the content of a viewport being laid out or updated, with the
/// viewport as the innermost scroll anchor, and returns how far content above
/// the viewport moved meanwhile.
///
/// `margin` is how far past the start of the visible rectangle handed to the
/// content the viewport itself begins, along `axis`. A viewport that keeps its
/// position some other way passes `None` for `axis`: content inside it then
/// reports nothing, and in particular nothing to a viewport around it.
///
/// The returned shift is positive when content above grew: the viewport moves
/// its offset toward the end by that much to keep showing the same content.
#[doc(hidden)]
#[inline]
pub fn with_scroll_anchor<R>(axis: Option<AnchorAxis>, margin: f32, layout: impl FnOnce() -> R) -> (R, f32) {
    let (result, report) = scroll_anchor_frame(axis, margin, None, layout);
    (result, report.shift)
}

/// [`with_scroll_anchor`], also asking content to bring `restore` back to the
/// line and collecting the item the line falls in.
///
/// A restored item moves the viewport like a shift does: the report's `shift`
/// includes it.
#[doc(hidden)]
pub fn scroll_anchor_frame<R>(
    axis: Option<AnchorAxis>,
    margin: f32,
    restore: Option<AnchorItem>,
    layout: impl FnOnce() -> R,
) -> (R, AnchorReport) {
    struct Pop;
    impl Drop for Pop {
        fn drop(&mut self) {
            ANCHORS.with(|anchors| anchors.borrow_mut().pop());
        }
    }
    ANCHORS.with(|anchors| {
        anchors.borrow_mut().push(Anchor {
            axis,
            margin,
            restore: restore.filter(|_| axis.is_some()),
            report: AnchorReport::default(),
        })
    });
    let pop = Pop;
    let result = layout();
    let report = ANCHORS.with(|anchors| {
        anchors
            .borrow()
            .last()
            .map_or(AnchorReport::default(), |anchor| anchor.report)
    });
    drop(pop);
    (result, report)
}

/// Takes the item the innermost viewport scrolling along `axis` asked to bring
/// back, so that only one piece of content restores it.
///
/// Content that takes it reports with [`shift_scroll_anchor`] how far the item,
/// placed `into` past its start, lies past the line.
#[doc(hidden)]
#[inline]
pub fn take_scroll_anchor_restore(axis: AnchorAxis) -> Option<AnchorItem> {
    ANCHORS.with(|anchors| {
        let mut anchors = anchors.borrow_mut();
        let anchor = anchors.last_mut().filter(|anchor| anchor.axis == Some(axis))?;
        let item = anchor.restore.take()?;
        anchor.report.restored = true;
        Some(item)
    })
}

/// Reports the item the innermost viewport begins in. Only the first report
/// counts, so content nested in content does not overwrite the item its
/// container reported, or the other way round.
#[doc(hidden)]
#[inline]
pub fn report_scroll_anchor_item(item: AnchorItem) {
    ANCHORS.with(|anchors| {
        if let Some(anchor) = anchors.borrow_mut().last_mut()
            && anchor.axis.is_some()
            && anchor.report.item.is_none()
        {
            anchor.report.item = Some(item);
        }
    });
}

/// Where the innermost viewport begins along `axis`, in the coordinates of
/// content whose visible rectangle begins at `visible_start` along that axis.
///
/// The line includes what content already reported moving the viewport by: the
/// viewport will follow, so a second look at the same content sees it where it
/// will begin, not where it began.
///
/// `None` when there is no viewport to anchor, or it scrolls along another axis.
/// Content that lies wholly before the line is above the viewport, and a change
/// of its size is reported with [`shift_scroll_anchor`].
#[doc(hidden)]
#[inline]
pub fn scroll_anchor_line(axis: AnchorAxis, visible_start: f32) -> Option<f32> {
    ANCHORS.with(|anchors| {
        anchors
            .borrow()
            .last()
            .filter(|anchor| anchor.axis == Some(axis))
            .map(|anchor| visible_start + anchor.margin + anchor.report.shift)
    })
}

/// Reports that content above the innermost viewport moved what follows it by
/// `delta` along the viewport's axis; positive when it grew.
#[doc(hidden)]
pub fn shift_scroll_anchor(delta: f32) {
    if delta == 0.0 || !delta.is_finite() {
        return;
    }
    ANCHORS.with(|anchors| {
        if let Some(anchor) = anchors.borrow_mut().last_mut()
            && anchor.axis.is_some()
        {
            anchor.report.shift += delta;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_viewport_there_is_no_line_and_a_shift_goes_nowhere() {
        assert_eq!(scroll_anchor_line(AnchorAxis::Vertical, 10.0), None);
        shift_scroll_anchor(5.0);
        let ((), shift) = with_scroll_anchor(Some(AnchorAxis::Vertical), 0.0, || {});
        assert_eq!(shift, 0.0, "a shift made outside reaches no later viewport");
    }

    #[test]
    fn the_line_is_the_margin_past_the_visible_start_on_the_viewports_axis_only() {
        with_scroll_anchor(Some(AnchorAxis::Vertical), 30.0, || {
            assert_eq!(scroll_anchor_line(AnchorAxis::Vertical, 100.0), Some(130.0));
            assert_eq!(scroll_anchor_line(AnchorAxis::Horizontal, 100.0), None);
        });
    }

    #[test]
    fn the_line_follows_what_was_reported_so_far() {
        with_scroll_anchor(Some(AnchorAxis::Vertical), 30.0, || {
            shift_scroll_anchor(25.0);
            assert_eq!(scroll_anchor_line(AnchorAxis::Vertical, 100.0), Some(155.0));
        });
    }

    #[test]
    fn shifts_add_up_for_the_innermost_viewport() {
        let ((), outer) = with_scroll_anchor(Some(AnchorAxis::Vertical), 0.0, || {
            shift_scroll_anchor(4.0);
            let ((), inner) = with_scroll_anchor(Some(AnchorAxis::Vertical), 0.0, || {
                shift_scroll_anchor(10.0);
                shift_scroll_anchor(-3.0);
            });
            assert_eq!(inner, 7.0);
            shift_scroll_anchor(1.0);
        });
        assert_eq!(outer, 5.0, "the inner viewport's shifts stay with it");
    }

    #[test]
    fn a_viewport_that_keeps_its_own_position_blocks_the_one_around_it() {
        let ((), outer) = with_scroll_anchor(Some(AnchorAxis::Vertical), 0.0, || {
            let ((), inner) = with_scroll_anchor(None, 0.0, || {
                assert_eq!(scroll_anchor_line(AnchorAxis::Vertical, 0.0), None);
                shift_scroll_anchor(10.0);
            });
            assert_eq!(inner, 0.0);
        });
        assert_eq!(outer, 0.0);
    }

    #[test]
    fn one_piece_of_content_takes_the_item_to_restore_and_the_first_report_counts() {
        let item = AnchorItem { index: 7, into: 12.0 };
        let ((), report) = scroll_anchor_frame(Some(AnchorAxis::Vertical), 0.0, Some(item), || {
            assert_eq!(take_scroll_anchor_restore(AnchorAxis::Horizontal), None, "another axis");
            assert_eq!(take_scroll_anchor_restore(AnchorAxis::Vertical), Some(item));
            assert_eq!(take_scroll_anchor_restore(AnchorAxis::Vertical), None, "taken once");
            report_scroll_anchor_item(AnchorItem { index: 3, into: 1.0 });
            report_scroll_anchor_item(AnchorItem { index: 4, into: 2.0 });
        });
        assert!(report.restored);
        assert_eq!(report.item, Some(AnchorItem { index: 3, into: 1.0 }));
    }

    #[test]
    fn a_viewport_that_keeps_its_own_position_restores_and_collects_nothing() {
        let item = AnchorItem { index: 7, into: 12.0 };
        let ((), report) = scroll_anchor_frame(None, 0.0, Some(item), || {
            assert_eq!(take_scroll_anchor_restore(AnchorAxis::Vertical), None);
            report_scroll_anchor_item(item);
        });
        assert_eq!(report, AnchorReport::default());
    }

    #[test]
    fn a_panic_inside_a_viewport_does_not_leave_it_open() {
        let result = std::panic::catch_unwind(|| {
            with_scroll_anchor(Some(AnchorAxis::Vertical), 0.0, || panic!("layout failed"));
        });
        assert!(result.is_err());
        assert_eq!(scroll_anchor_line(AnchorAxis::Vertical, 0.0), None);
    }
}
