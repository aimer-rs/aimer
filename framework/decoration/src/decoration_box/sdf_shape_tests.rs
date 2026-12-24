use std::time::Duration;

use aimer_animation::{SdfAnimation, SdfLook, curves};
use aimer_attribute::{ResolvedSize, Vec2d};
use aimer_canvas::Canvas;
use aimer_color::prelude::Color;
use aimer_container::SizedBox;
use aimer_cupid::draw_cmd::{DrawCommand, FADE_MASK_PIPELINE_NAME, Rect, RenderTree};
use aimer_cupid::effects::{SDF_PIPELINE_NAME, SdfDraw};
use aimer_shape::{SdfFrame, SdfShape, ShapeFit, ShapePreset, ShapeSdf};
use aimer_widget::Widget;

use super::tests::{context, record};
use crate::{ClipShape, Decoration, SdfShapeDecoration};

fn frame(mix: f32) -> SdfFrame {
    SdfFrame {
        from: ShapePreset::Circle.into(),
        to: ShapePreset::Cookie9.into(),
        mix,
        look: SdfLook::CRISP,
    }
}

fn paint(decoration: &SdfShapeDecoration, origin: Vec2d, size: ResolvedSize) -> Vec<DrawCommand> {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, 200.0, 160.0)).unwrap();
    let canvas = Canvas::of(&tree.context(root).unwrap());
    decoration.paint(&canvas, origin, size, 2.0);
    canvas.finish();
    tree.draw_list_snapshot(root).unwrap().commands.to_vec()
}

fn drawn(command: &DrawCommand) -> SdfDraw {
    match command {
        DrawCommand::DrawCustom { pipeline_name, data } if pipeline_name.as_ref() == SDF_PIPELINE_NAME => {
            SdfDraw::decode(data).expect("a payload the pipeline can read")
        }
        other => panic!("expected an SDF draw, got {other:?}"),
    }
}

const ORIGIN: Vec2d = Vec2d { x: 3.0, y: 4.0 };

#[test]
fn a_frame_is_one_draw_naming_both_outlines_and_the_mix() {
    let decoration = SdfShapeDecoration::new(frame(0.25)).color(Color::RED);
    let commands = paint(
        &decoration,
        ORIGIN,
        ResolvedSize {
            width: 40.0,
            height: 40.0,
        },
    );
    assert_eq!(commands.len(), 1);
    let draw = drawn(&commands[0]);
    assert_eq!(draw.from, ShapePreset::Circle.shared().id());
    assert_eq!(draw.to, ShapePreset::Cookie9.shared().id());
    assert_eq!(draw.mix, 0.25);
    assert_eq!(draw.shape_box, [3.0, 4.0, 40.0, 40.0]);
    assert_eq!(draw.fill, [1.0, 0.0, 0.0, 1.0]);
    // The ring and the halo follow the fill until they are told otherwise.
    assert_eq!(draw.outline_color, draw.fill);
    assert_eq!(draw.glow_color, draw.fill);
}

#[test]
fn the_ring_and_the_halo_can_have_their_own_colours() {
    let decoration = SdfShapeDecoration::new(frame(0.0))
        .color(Color::RED)
        .outline_color(Color::BLUE)
        .glow_color(Color::WHITE);
    let draw = drawn(
        &paint(
            &decoration,
            ORIGIN,
            ResolvedSize {
                width: 40.0,
                height: 40.0,
            },
        )[0],
    );
    assert_eq!(draw.fill, [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(draw.outline_color, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(draw.glow_color, [1.0; 4]);
}

#[test]
fn contain_keeps_the_square_centred_and_fill_stretches_it() {
    let size = ResolvedSize {
        width: 80.0,
        height: 40.0,
    };
    let contain = drawn(&paint(&SdfShapeDecoration::new(frame(0.0)), ORIGIN, size)[0]);
    assert_eq!(
        contain.shape_box,
        [3.0 + 20.0, 4.0, 40.0, 40.0],
        "centred in the wide box"
    );
    let fill = drawn(&paint(&SdfShapeDecoration::new(frame(0.0)).fit(ShapeFit::Fill), ORIGIN, size)[0]);
    assert_eq!(fill.shape_box, [3.0, 4.0, 80.0, 40.0]);
    // Another fit is Contain.
    let cover = drawn(&paint(&SdfShapeDecoration::new(frame(0.0)).fit(ShapeFit::Cover), ORIGIN, size)[0]);
    assert_eq!(cover.shape_box, contain.shape_box);
}

#[test]
fn the_look_travels_with_the_draw_and_is_kept_in_range() {
    let mut looked = frame(0.5);
    looked.look = SdfLook {
        softness: 0.02,
        outline: 0.03,
        glow: 9.0,
    };
    let draw = drawn(
        &paint(
            &SdfShapeDecoration::new(looked),
            ORIGIN,
            ResolvedSize {
                width: 40.0,
                height: 40.0,
            },
        )[0],
    );
    assert_eq!((draw.softness, draw.outline), (0.02, 0.03));
    assert_eq!(draw.glow, aimer_shape::SDF_SPREAD, "clamped to what the field can hold");
}

#[test]
fn a_box_with_no_area_or_a_nonfinite_size_paints_nothing() {
    let decoration = SdfShapeDecoration::new(frame(0.0));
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
        assert!(paint(&decoration, ORIGIN, size).is_empty(), "{size:?}");
        assert_eq!(decoration.paint_outsets(size, 1.0), [0.0; 4], "{size:?}");
    }
}

#[test]
fn a_morph_that_is_not_finite_paints_nothing() {
    let decoration = SdfShapeDecoration::new(frame(f32::NAN));
    assert!(
        paint(
            &decoration,
            ORIGIN,
            ResolvedSize {
                width: 40.0,
                height: 40.0
            }
        )
        .is_empty()
    );
}

#[test]
fn the_decoration_keeps_the_fields_the_renderer_looks_up() {
    let custom = SdfShape::from(
        aimer_shape::ShapePath::builder()
            .move_to(0.0, 0.0)
            .line_to(9.0, 0.0)
            .line_to(0.0, 4.0)
            .close()
            .build()
            .expect("a triangle"),
    );
    let id = custom.id();
    let decoration = SdfShapeDecoration::new(SdfFrame {
        from: ShapePreset::Circle.into(),
        to: custom,
        mix: 0.5,
        look: SdfLook::CRISP,
    });
    assert!(ShapeSdf::lookup(id).is_none(), "nothing has asked for it yet");
    let commands = paint(
        &decoration,
        ORIGIN,
        ResolvedSize {
            width: 40.0,
            height: 40.0,
        },
    );
    assert_eq!(commands.len(), 1);
    assert!(ShapeSdf::lookup(id).is_some(), "painted, and held by the decoration");
    drop(decoration);
    assert!(ShapeSdf::lookup(id).is_none(), "let go with it");
}

#[test]
fn glow_and_a_soft_edge_are_declared_as_paint_outsets() {
    let side = ResolvedSize {
        width: 40.0,
        height: 40.0,
    };
    let crisp = SdfShapeDecoration::new(frame(0.0));
    assert_eq!(crisp.paint_outsets(side, 1.0), [0.5; 4], "only the anti-aliasing");

    let mut glowing = frame(0.0);
    glowing.look.glow = 0.1;
    let glow = SdfShapeDecoration::new(glowing.clone());
    assert_eq!(
        glow.paint_outsets(side, 1.0),
        [4.5; 4],
        "a tenth of the side, and the edge"
    );

    let mut soft = frame(0.0);
    soft.look.softness = 0.1;
    assert_eq!(
        SdfShapeDecoration::new(soft).paint_outsets(side, 1.0),
        [2.5; 4],
        "half of it each way"
    );

    // The wide box leaves room beside the centred shape, so only the top and
    // bottom need declaring.
    let wide = ResolvedSize {
        width: 80.0,
        height: 40.0,
    };
    assert_eq!(glow.paint_outsets(wide, 1.0), [0.0, 4.5, 0.0, 4.5]);
    // Stretched to the box it has none to spare.
    let stretched = SdfShapeDecoration::new(glowing).fit(ShapeFit::Fill);
    assert_eq!(stretched.paint_outsets(wide, 1.0), [4.5; 4]);
}

#[test]
fn the_content_hash_follows_everything_that_is_painted() {
    let hash = |decoration: SdfShapeDecoration| decoration.content_hash().expect("a hash");
    let base = || SdfShapeDecoration::new(frame(0.5));
    assert_eq!(hash(base()), hash(base()));
    assert_ne!(hash(base()), hash(SdfShapeDecoration::new(frame(0.6))));
    assert_ne!(hash(base()), hash(base().fit(ShapeFit::Fill)));
    assert_ne!(hash(base()), hash(base().color(Color::RED)));
    assert_ne!(hash(base()), hash(base().outline_color(Color::RED)));
    let mut glowing = frame(0.5);
    glowing.look.glow = 0.05;
    assert_ne!(hash(base()), hash(SdfShapeDecoration::new(glowing)));
    let mut other = frame(0.5);
    other.to = ShapePreset::Heart.into();
    assert_ne!(hash(base()), hash(SdfShapeDecoration::new(other)));
}

#[test]
fn an_animation_drives_the_decoration_through_its_frames() {
    let morph = SdfAnimation::new(
        ShapePreset::Circle,
        ShapePreset::Heart,
        Duration::from_millis(100),
        curves::LINEAR,
    );
    let mixes: Vec<f32> = [0.0, 0.5, 1.0]
        .into_iter()
        .map(|progress| {
            let decoration = SdfShapeDecoration::new(morph.frame_at(progress));
            drawn(
                &paint(
                    &decoration,
                    ORIGIN,
                    ResolvedSize {
                        width: 40.0,
                        height: 40.0,
                    },
                )[0],
            )
            .mix
        })
        .collect();
    assert_eq!(mixes, [0.0, 0.5, 1.0]);
}

fn is_fade_marker(command: &DrawCommand) -> bool {
    matches!(command, DrawCommand::DrawCustom { pipeline_name, data }
        if pipeline_name.as_ref() == FADE_MASK_PIPELINE_NAME && data.is_empty())
}

#[tokio::test]
async fn a_morphing_clip_is_a_mask_drawn_from_the_blend() {
    for scale in [1.0, 2.0] {
        let ctx = context(scale);
        let element = ClipShape::new()
            .morph(frame(0.5))
            // Square box, where a plain circle would have been a rounded clip.
            .child(SizedBox::new().width(40.0).height(40.0))
            .to_element(&ctx);
        let commands = record(&element, &ctx);
        assert!(
            matches!(commands.as_slice(), [marker, shape] if is_fade_marker(marker) && drawn(shape).mix == 0.5),
            "scale {scale}: the fade marker, then the blend: {commands:?}"
        );
    }
}

#[tokio::test]
async fn a_morphing_clip_ignores_the_ring_and_the_halo() {
    let ctx = context(1.0);
    let mut looked = frame(0.5);
    looked.look = SdfLook {
        softness: 0.02,
        outline: 0.05,
        glow: 0.1,
    };
    let element = ClipShape::new()
        .morph(looked)
        .child(SizedBox::new().width(40.0).height(40.0))
        .to_element(&ctx);
    let commands = record(&element, &ctx);
    let draw = drawn(&commands[1]);
    assert_eq!(
        (draw.softness, draw.outline, draw.glow),
        (0.02, 0.0, 0.0),
        "only the soft edge"
    );
    assert_eq!(draw.fill, [1.0; 4], "the mask is read as alpha, drawn opaque");
}

#[test]
fn the_widget_hash_follows_the_morph() {
    let hash = |widget: ClipShape<SizedBox>| widget.hash().expect("SizedBox hashes");
    let sized = || SizedBox::new().width(10.0).height(10.0);
    let morphing = |mix: f32| ClipShape::new().morph(frame(mix)).child(sized());
    assert_eq!(hash(morphing(0.5)), hash(morphing(0.5)));
    assert_ne!(hash(morphing(0.5)), hash(morphing(0.6)));
    assert_ne!(hash(morphing(0.5)), hash(ClipShape::new().child(sized())));
}

#[test]
fn choosing_a_shape_after_a_morph_replaces_it() {
    let sized = || SizedBox::new().width(10.0).height(10.0);
    let hash = |widget: ClipShape<SizedBox>| widget.hash().expect("SizedBox hashes");
    assert_eq!(
        hash(
            ClipShape::new()
                .morph(frame(0.5))
                .preset(ShapePreset::Heart)
                .child(sized())
        ),
        hash(ClipShape::new().preset(ShapePreset::Heart).child(sized())),
    );
}
