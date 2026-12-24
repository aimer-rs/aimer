//! Text aligned inside a box larger than itself paints away from its own box,
//! and where it paints is what has to be repainted when it changes: anything
//! less leaves pieces of the old text, anything more is work for nothing.

use super::*;

use aimer_style::TextAlign;
use aimer_text::{RichText, SelectionArea, Text, TextSpan};

type Handle = Rc<RefCell<Option<StateUpdater<Reading>>>>;

const BOX: (f32, f32) = (300.0, 200.0);

/// The ways a text is painted, which place it separately.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Plain,
    Paragraph,
    Italic,
    Selectable,
    Rich,
}

struct Cell {
    kind: Kind,
    align: TextAlign,
    handle: Handle,
}

impl Widget for Cell {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        aimer_widget::StatefulElement::new::<Self, Reading>(self, ctx).0.boxed()
    }
}

struct Reading {
    kind: Kind,
    align: TextAlign,
    text: &'static str,
    handle: Handle,
}

impl State<Cell> for Reading {
    fn create(widget: Cell) -> Self {
        Self {
            kind: widget.kind,
            align: widget.align,
            text: "28.3 ms",
            handle: widget.handle,
        }
    }

    fn build(this: StateView<Self>, _: &BuildContext) -> impl Widget {
        *this.handle.borrow_mut() = Some(this.updater());
        let text = Text::new(this.text).text_align(this.align);
        let text = match this.kind {
            Kind::Plain => text.boxed(),
            Kind::Paragraph => text.letter_spacing(1.0).boxed(),
            Kind::Italic => text
                .text_style(aimer_style::TextStyle::new().font_style(aimer_style::FontStyle::Italic))
                .boxed(),
            Kind::Selectable => text.boxed(),
            Kind::Rich => RichText::new(TextSpan::new(this.text)).text_align(this.align).boxed(),
        };
        let cell = aimer_container::Container::new().width(BOX.0).height(BOX.1).child(text);
        // Text in a selection area is another element.
        if matches!(this.kind, Kind::Selectable) {
            SelectionArea::new().child(cell).boxed()
        } else {
            cell.boxed()
        }
    }
}

/// The left, top, right and bottom of what is repainted when the text changes.
fn repainted(kind: Kind, align: TextAlign) -> [f32; 4] {
    let handle = Handle::default();
    let mut app = AimerApp::start_headless_with(
        Cell {
            kind,
            align,
            handle: handle.clone(),
        },
        HeadlessOptions {
            size: PhysicalSize::new(800, 600),
            scale_factor: 1.0,
        },
    );
    app.pump_frames(4);
    handle
        .borrow()
        .as_ref()
        .expect("built")
        .set_state(|state| state.text = "11 ms");
    let (_, packet) = direct_headless_frame_packet(&mut app);
    packet
        .metadata()
        .damage()
        .regions()
        .iter()
        .fold([f32::MAX, f32::MAX, 0.0, 0.0], |all, region| {
            let (x, y) = (region.x as f32, region.y as f32);
            [
                all[0].min(x),
                all[1].min(y),
                all[2].max(x + region.width as f32),
                all[3].max(y + region.height as f32),
            ]
        })
}

const ALIGNS: [(TextAlign, f32, f32); 9] = [
    (TextAlign::TopLeft, 0.0, 0.0),
    (TextAlign::TopCenter, 0.5, 0.0),
    (TextAlign::TopRight, 1.0, 0.0),
    (TextAlign::MidLeft, 0.0, 0.5),
    (TextAlign::MidCenter, 0.5, 0.5),
    (TextAlign::MidRight, 1.0, 0.5),
    (TextAlign::BotLeft, 0.0, 1.0),
    (TextAlign::BotCenter, 0.5, 1.0),
    (TextAlign::BotRight, 1.0, 1.0),
];

/// Changes the text under every alignment, and checks that what is repainted
/// reaches from the text's own box, at the start of the parent, to the end of
/// where it is painted: all of the old text and no further.
fn check(kind: Kind) {
    let [_, _, width, height] = repainted(kind, TextAlign::TopLeft);
    assert!(
        width > 30.0 && width < 100.0 && height > 10.0 && height < 40.0,
        "{kind:?}: {width} x {height}"
    );
    let mut wrong = Vec::new();
    for (align, across, down) in ALIGNS {
        let expected = [
            0.0,
            0.0,
            width + (BOX.0 - width) * across,
            height + (BOX.1 - height) * down,
        ];
        let got = repainted(kind, align);
        // Italics lean out of their box by half their size, and pixels round outward.
        let near = if matches!(kind, Kind::Italic) { 8.0 } else { 2.0 };
        if expected
            .iter()
            .zip(got)
            .any(|(expected, got)| (expected - got).abs() > near)
        {
            wrong.push(format!("{align:?}: expected {expected:?}, repainted {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{kind:?} {wrong:#?}");
}

#[test]
fn changed_plain_text_is_repainted_where_it_is_aligned() {
    check(Kind::Plain);
}

#[test]
fn a_changed_paragraph_is_repainted_where_it_is_aligned() {
    check(Kind::Paragraph);
}

#[test]
fn changed_italic_text_is_repainted_where_it_is_aligned() {
    check(Kind::Italic);
}

/// These two paint in their own box whatever their alignment, so nothing beyond
/// it is repainted.
#[test]
fn changed_selectable_and_rich_text_repaint_only_their_own_box() {
    for kind in [Kind::Selectable, Kind::Rich] {
        let own = repainted(kind, TextAlign::TopLeft);
        for (align, ..) in ALIGNS {
            assert_eq!(repainted(kind, align), own, "{kind:?} {align:?}");
        }
    }
}
