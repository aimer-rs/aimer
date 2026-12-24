use crate::{ClipShape, Decoration, ShapeDecoration};
use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::Canvas;
use aimer_container::{SizedBox, ZeroSizedBox};
use aimer_cupid::draw_cmd::{DrawCommand, FADE_MASK_PIPELINE_NAME, Rect, RenderTree};
use aimer_shape::{ShapeFit, ShapePreset};
use aimer_widget::{EventTreeRole, FocusNode, Focusable, Widget};

use super::tests::{context, record};

fn is_marker(command: &DrawCommand) -> bool {
    matches!(command, DrawCommand::DrawCustom { pipeline_name, data }
        if pipeline_name.as_ref() == FADE_MASK_PIPELINE_NAME && data.is_empty())
}

fn destination(command: &DrawCommand) -> Rect {
    match command {
        DrawCommand::Svg { destination, .. } => *destination,
        other => panic!("expected an SVG command, got {other:?}"),
    }
}

/// Paints one decoration straight onto a canvas, as a decoration box would.
fn paint(decoration: &ShapeDecoration, origin: Vec2d, size: ResolvedSize) -> Vec<DrawCommand> {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, 200.0, 160.0)).unwrap();
    let canvas = Canvas::of(&tree.context(root).unwrap());
    decoration.paint(&canvas, origin, size, 2.0);
    canvas.finish();
    tree.draw_list_snapshot(root).unwrap().commands.to_vec()
}

#[test]
fn a_shape_decoration_draws_one_svg_over_exactly_its_box() {
    let commands = paint(
        &ShapeDecoration::preset(ShapePreset::Heart),
        Vec2d { x: 3.0, y: 4.0 },
        ResolvedSize {
            width: 80.0,
            height: 40.0,
        },
    );
    assert_eq!(commands.len(), 1);
    assert_eq!(destination(&commands[0]), Rect::new(3.0, 4.0, 80.0, 40.0));
}

#[test]
fn a_box_with_no_area_or_a_nonfinite_size_paints_nothing() {
    let decoration = ShapeDecoration::preset(ShapePreset::Circle);
    for size in [
        ResolvedSize {
            width: 0.0,
            height: 40.0,
        },
        ResolvedSize {
            width: 40.0,
            height: 0.0,
        },
        ResolvedSize {
            width: f32::NAN,
            height: 40.0,
        },
        ResolvedSize {
            width: 40.0,
            height: f32::INFINITY,
        },
        ResolvedSize {
            width: -1.0,
            height: 40.0,
        },
    ] {
        assert!(
            paint(&decoration, Vec2d { x: 0.0, y: 0.0 }, size).is_empty(),
            "{size:?}"
        );
    }
}

#[test]
fn fit_decides_how_the_unit_path_is_scaled_into_the_box() {
    let size = ResolvedSize {
        width: 80.0,
        height: 40.0,
    };
    // Circle is 1 x 1: Contain keeps it round at the short side, Fill stretches it.
    let contain = ShapeDecoration::preset(ShapePreset::Circle)
        .fit(ShapeFit::Contain)
        .transform(size)
        .expect("a finite box");
    assert_eq!((contain.sx, contain.sy), (40.0, 40.0));
    assert_eq!((contain.tx, contain.ty), (20.0, 0.0), "centred in the box");

    let fill = ShapeDecoration::preset(ShapePreset::Circle)
        .fit(ShapeFit::Fill)
        .transform(size)
        .expect("a finite box");
    assert_eq!((fill.sx, fill.sy), (80.0, 40.0));
    assert_eq!((fill.tx, fill.ty), (0.0, 0.0));

    // The path's own bounds are what is fitted, so a wide shape is not stretched.
    let semicircle = ShapePreset::Semicircle.path().bounds();
    let wide = ShapeDecoration::preset(ShapePreset::Semicircle)
        .transform(ResolvedSize {
            width: 100.0,
            height: 100.0,
        })
        .expect("a finite box");
    assert_eq!(wide.sx, 100.0 / semicircle.width());
    assert_eq!(wide.sx, wide.sy);
}

#[test]
fn contain_is_the_default_fit() {
    let size = ResolvedSize {
        width: 50.0,
        height: 100.0,
    };
    let default = ShapeDecoration::preset(ShapePreset::Square).transform(size);
    let contain = ShapeDecoration::preset(ShapePreset::Square)
        .fit(ShapeFit::Contain)
        .transform(size);
    assert_eq!(default, contain);
}

#[test]
fn the_content_hash_covers_path_fit_and_color() {
    let hash = |decoration: ShapeDecoration| decoration.content_hash().expect("a hash");
    let heart = || ShapeDecoration::preset(ShapePreset::Heart);
    assert_eq!(hash(heart()), hash(heart()));
    assert_ne!(hash(heart()), hash(ShapeDecoration::preset(ShapePreset::Circle)));
    assert_ne!(hash(heart()), hash(heart().fit(ShapeFit::Fill)));
    assert_ne!(hash(heart()), hash(heart().color(aimer_color::prelude::Color::RED)));
}

#[tokio::test]
async fn a_clip_shape_heads_its_list_with_the_fade_marker_then_the_shape() {
    for scale in [1.0, 2.0] {
        let ctx = context(scale);
        let element = ClipShape::new()
            .preset(ShapePreset::Heart)
            .child(SizedBox::new().width(60.0).height(20.0))
            .to_element(&ctx);
        let commands = record(&element, &ctx);
        assert!(
            matches!(commands.as_slice(), [marker, DrawCommand::Svg { .. }] if is_marker(marker)),
            "scale {scale}: marker, then the shape: {commands:?}"
        );
        // Decorations paint in logical pixels whatever the display scale.
        assert_eq!(
            destination(&commands[1]),
            Rect::new(0.0, 0.0, 60.0, 20.0),
            "scale {scale}"
        );
    }
}

#[tokio::test]
async fn a_clip_shape_without_a_choice_clips_to_a_circle() {
    let ctx = context(1.0);
    let default = ClipShape::new().child(SizedBox::new().width(40.0).height(40.0));
    let circle = ClipShape::new()
        .preset(ShapePreset::Circle)
        .child(SizedBox::new().width(40.0).height(40.0));
    assert_eq!(default.hash(), circle.hash());

    // Where a clip cannot be a rounded corner, which is a box that is not square,
    // the shape is drawn: a circle in a wide box is the round middle of it.
    let wide = ClipShape::new().child(SizedBox::new().width(40.0).height(20.0));
    let commands = record(&wide.to_element(&ctx), &ctx);
    assert!(
        matches!(commands.as_slice(), [marker, DrawCommand::Svg { .. }] if is_marker(marker)),
        "{commands:?}"
    );
}

#[test]
fn the_widget_hash_follows_shape_and_fit() {
    let hash = |widget: ClipShape<SizedBox>| widget.hash().expect("SizedBox hashes");
    let sized = || SizedBox::new().width(10.0).height(10.0);
    let heart = || ClipShape::new().preset(ShapePreset::Heart).child(sized());
    assert_eq!(hash(heart()), hash(heart()));
    assert_ne!(
        hash(heart()),
        hash(ClipShape::new().preset(ShapePreset::Pill).child(sized()))
    );
    assert_ne!(
        hash(heart()),
        hash(
            ClipShape::new()
                .preset(ShapePreset::Heart)
                .fit(ShapeFit::Fill)
                .child(sized())
        )
    );
}

#[tokio::test]
async fn a_clip_shape_keeps_its_childs_layout_and_events() {
    let ctx = context(1.0);
    let focus = FocusNode::new();
    let element = ClipShape::new()
        .preset(ShapePreset::Pentagon)
        .child(Focusable::new().node(focus.clone()).child(ZeroSizedBox))
        .to_element(&ctx);
    assert_eq!(element.event_tree_role(), EventTreeRole::Transparent);
    assert!(element.focus_node().is_none());
    let mut structural = 0;
    element.structural_children(&mut |_| structural += 1);
    assert_eq!(structural, 1);
}

/// The radii the clip shape's element asks for its child, and whether it
/// overrides the child's geometry, as a parent's tree sync reads them.
fn child_clip(element: &dyn aimer_widget::Element, ctx: &aimer_widget::base::BuildContext) -> ([f32; 4], bool) {
    use aimer_widget::{Drawable, VisitorElement};
    let mut found = None;
    element.visit_children(&mut |child| {
        found = Some((
            element.child_clip_radius(ctx, child),
            element.child_geometry(ctx, child).is_some(),
        ));
    });
    found.expect("a clip shape has one child")
}

#[tokio::test]
async fn a_circle_in_a_square_box_is_a_rounded_clip_and_draws_no_mask() {
    for (scale, side) in [(1.0, 40.0), (2.0, 40.0), (1.0, 96.0)] {
        let ctx = context(scale);
        let element = ClipShape::new()
            .preset(ShapePreset::Circle)
            .child(SizedBox::new().width(side).height(side))
            .to_element(&ctx);
        // Nothing to fade by and nothing to draw: the child is clipped instead, so
        // the node is no offscreen group.
        assert!(record(&element, &ctx).is_empty(), "scale {scale}: no marker, no shape");
        let (radii, overrides_geometry) = child_clip(element.as_ref(), &ctx);
        assert_eq!(radii, [side / 2.0; 4], "scale {scale}: half the side is a circle");
        assert!(
            overrides_geometry,
            "scale {scale}: the child's clip is placed by the parent"
        );
    }
}

#[tokio::test]
async fn a_square_preset_in_a_square_box_is_a_rounded_clip_of_its_corner_radius() {
    let ctx = context(2.0);
    let element = ClipShape::new()
        .preset(ShapePreset::Square)
        .child(SizedBox::new().width(50.0).height(50.0))
        .to_element(&ctx);
    assert!(record(&element, &ctx).is_empty());
    // The preset's corners are 0.3 of its side.
    let (radii, _) = child_clip(element.as_ref(), &ctx);
    for radius in radii {
        assert!((radius - 15.0).abs() < 1e-4, "{radii:?}");
    }
}

#[tokio::test]
async fn any_other_shape_or_box_keeps_the_mask() {
    let ctx = context(1.0);
    let masked = |widget: ClipShape<SizedBox>| {
        let element = widget.to_element(&ctx);
        let commands = record(&element, &ctx);
        let (radii, overrides_geometry) = child_clip(element.as_ref(), &ctx);
        assert_eq!(radii, [0.0; 4], "a mask clips nothing by corner");
        assert!(!overrides_geometry);
        commands.first().is_some_and(is_marker) && commands.len() == 2
    };
    let sized = |width: f32, height: f32| SizedBox::new().width(width).height(height);
    // Another outline in a square box.
    assert!(masked(
        ClipShape::new().preset(ShapePreset::Heart).child(sized(40.0, 40.0))
    ));
    assert!(masked(
        ClipShape::new().preset(ShapePreset::Pill).child(sized(40.0, 40.0))
    ));
    // A circle or a square in a box that is not square.
    assert!(masked(
        ClipShape::new().preset(ShapePreset::Circle).child(sized(60.0, 40.0))
    ));
    assert!(masked(
        ClipShape::new().preset(ShapePreset::Square).child(sized(40.0, 60.0))
    ));
    // A path of the caller's own, even one drawn like a circle.
    let custom = aimer_shape::ShapePathBuilder::new()
        .move_to(0.0, 0.0)
        .line_to(1.0, 0.0)
        .line_to(1.0, 1.0)
        .close()
        .build()
        .expect("a triangle");
    assert!(masked(ClipShape::new().path(custom).child(sized(40.0, 40.0))));
}

/// A clip that the child has of its own takes the corners of the shape along only where it reaches them.
#[test]
fn a_narrowed_clip_is_rounded_where_the_corners_still_cut_it() {
    use crate::narrowed_clip_radii;
    use aimer_cupid::draw_cmd::Rect;

    let whole = Rect::new(0.0, 0.0, 100.0, 60.0);
    let narrowed = |rect| narrowed_clip_radii(whole, rect, [12.0, 12.0, -12.0, 0.0]);
    assert_eq!(narrowed(whole), [12.0, 12.0, -12.0, 0.0]);
    assert_eq!(narrowed(Rect::new(20.0, 20.0, 60.0, 20.0)), [0.0; 4]);
    assert_eq!(narrowed(Rect::new(0.0, 20.0, 100.0, 40.0)), [0.0, 0.0, -12.0, 0.0]);
    let [first, _, continuous, square] = narrowed(Rect::new(1.0, 1.0, 98.0, 58.0));
    assert!(first > 8.0 && first < 12.0, "{first}");
    assert_eq!(continuous, -first, "a continuous corner stays one");
    assert_eq!(square, 0.0);
    assert_eq!(narrowed(Rect::new(30.0, 30.0, 0.0, 0.0)), [0.0; 4], "nothing is left");
}

/// Scrolled content, whose own clip is the upper half of the circle it is shown in.
#[tokio::test]
async fn a_shape_does_not_round_the_side_of_a_child_that_is_clipped_shorter() {
    use aimer_widget::{Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement, Widget};

    struct Half;
    impl Drawable for Half {
        fn update(&self, _ctx: &aimer_widget::base::BuildContext) {}
        fn retained_clip(&self, _ctx: &aimer_widget::base::BuildContext) -> Option<aimer_cupid::draw_cmd::Rect> {
            Some(aimer_cupid::draw_cmd::Rect::new(0.0, 0.0, 40.0, 20.0))
        }
    }
    impl EventElement for Half {}
    impl Rebuildable for Half {}
    impl VisitorElement for Half {}
    impl LayoutElement for Half {
        fn computed_size(&self, _ctx: &aimer_widget::base::BuildContext) -> aimer_attribute::ResolvedSize {
            aimer_attribute::ResolvedSize {
                width: 40.0,
                height: 40.0,
            }
        }
    }
    impl Element for Half {
        fn name(&self) -> &'static str {
            "Half"
        }
    }
    impl Widget for Half {
        fn to_element(self, _ctx: &aimer_widget::base::BuildContext) -> aimer_widget::AnyElement {
            Element::boxed(self)
        }
    }

    let ctx = context(1.0);
    let element = ClipShape::new()
        .preset(ShapePreset::Circle)
        .child(Half)
        .to_element(&ctx);
    let (radii, _) = child_clip(element.as_ref(), &ctx);
    assert_eq!(radii, [20.0, 20.0, 0.0, 0.0]);
}
