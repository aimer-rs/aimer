//! A plain text with [`TextOverflow::Ellipsis`] in boxes of several widths.

use aimer_attribute::BoxConstraint;
use aimer_style::{LineHeight, TextAlign, TextOverflow, TextStyle};
use aimer_widget::{Drawable, LayoutCache, LayoutElement};

use super::paint_data_tests::context;
use super::*;

const TITLE: &str = "Victory over Genocide Day";

fn text(text: &'static str, overflow: TextOverflow, align: TextAlign) -> RawTextWidget {
    RawTextWidget {
        text: TextSource::Static(text),
        text_style: TextStyle::new().font_size(16).text_overflow(overflow),
        text_align: align,
        line_height: LineHeight::Normal,
        text_indent: 0.0,
        ranges: None,
        cache: LayoutCache::new(),
        _typeface: Cell::new(None),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().build().unwrap()
}

#[test]
fn a_title_too_wide_for_its_box_is_drawn_with_an_ellipsis() {
    let runtime = runtime();
    let ctx = context(&runtime, 80.0, 40.0, 2.0);
    let widget = text(TITLE, TextOverflow::Ellipsis, TextAlign::TopLeft);

    let paint = widget.local_v2_paint_data(&ctx).unwrap();
    let shown = paint.shortened.expect("it is shortened");

    let kept = shown.strip_suffix('…').expect("it ends with an ellipsis");
    assert!(TITLE.starts_with(kept) && !kept.is_empty(), "{shown}");
    let size = widget.computed_size(&ctx);
    assert!(size.width > 40.0 && size.width <= 80.5, "{size:?}");
    assert!(widget.can_paint(&ctx));
}

#[test]
fn a_title_that_fits_is_drawn_as_it_is() {
    let runtime = runtime();
    let ctx = context(&runtime, 600.0, 40.0, 1.0);
    let widget = text(TITLE, TextOverflow::Ellipsis, TextAlign::TopLeft);
    let clipped = text(TITLE, TextOverflow::Clip, TextAlign::TopLeft);

    assert!(widget.local_v2_paint_data(&ctx).unwrap().shortened.is_none());
    assert_eq!(widget.computed_size(&ctx), clipped.computed_size(&ctx));
}

/// A box that hugs the text is exactly as wide as the text said it is.
#[test]
fn a_box_as_wide_as_the_text_does_not_shorten_it() {
    let runtime = runtime();
    for scale in [1.0, 1.5, 2.0, 3.0] {
        let widget = text(TITLE, TextOverflow::Ellipsis, TextAlign::TopLeft);
        let size = widget.computed_size(&context(&runtime, 600.0, 40.0, scale));
        let hugging = context(&runtime, size.width, size.height, scale);
        assert!(
            widget.local_v2_paint_data(&hugging).unwrap().shortened.is_none(),
            "at {scale}"
        );
    }
}

#[test]
fn another_width_or_layout_is_shortened_again() {
    let runtime = runtime();
    let widget = text(TITLE, TextOverflow::Ellipsis, TextAlign::TopLeft);
    let shown = |width| {
        widget
            .local_v2_paint_data(&context(&runtime, width, 40.0, 1.0))
            .unwrap()
            .shortened
    };

    let narrow = shown(60.0).unwrap();
    assert!(
        Arc::ptr_eq(&narrow, &shown(60.0).unwrap()),
        "the same box is remembered"
    );
    assert!(shown(120.0).unwrap().len() > narrow.len());
    assert!(shown(600.0).is_none());
    widget.invalidate_layout();
    assert_eq!(shown(60.0).unwrap(), narrow);
}

#[test]
fn a_shortened_title_keeps_its_alignment() {
    let runtime = runtime();
    let ctx = context(&runtime, 80.0, 40.0, 1.0);
    for (align, name) in [(TextAlign::MidCenter, "Center"), (TextAlign::MidRight, "Right")] {
        let paint = text(TITLE, TextOverflow::Ellipsis, align)
            .local_v2_paint_data(&ctx)
            .unwrap();
        assert!(paint.shortened.is_some());
        assert_eq!(format!("{:?}", paint.horizontal_align), name);
        assert!(paint.aligned.1 > 0.0, "it is in the middle of the box");
    }
}

/// The width the layout allows counts, also when the parent is wider.
#[test]
fn a_constraint_narrower_than_the_parent_shortens_too() {
    let runtime = runtime();
    let mut ctx = context(&runtime, 600.0, 40.0, 1.0);
    ctx.box_constraint = BoxConstraint {
        max_width: 80.0,
        ..ctx.box_constraint
    };
    let widget = text(TITLE, TextOverflow::Ellipsis, TextAlign::TopLeft);
    assert!(widget.computed_size(&ctx).width <= 81.0);
    assert!(widget.local_v2_paint_data(&ctx).unwrap().shortened.is_some());
}

#[test]
fn clipped_and_wrapped_texts_are_never_shortened() {
    let runtime = runtime();
    let ctx = context(&runtime, 80.0, 40.0, 1.0);
    for overflow in [TextOverflow::Clip, TextOverflow::Wrap] {
        let paint = text(TITLE, overflow, TextAlign::TopLeft)
            .local_v2_paint_data(&ctx)
            .unwrap();
        assert!(paint.shortened.is_none(), "{overflow:?}");
    }
}
