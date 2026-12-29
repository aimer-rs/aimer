//! WebGL2 tests that drive the real renderer onto a canvas, in a browser.
//!
//! WebGL2 stores what the renderer draws bottom-up and what is uploaded
//! top-down. These tests lay a red upper half over a blue lower half and read
//! the canvas back after something sampled it, so a picture that was turned
//! over on the way shows at once.

use std::sync::Arc;

use aimer_material_pipeline::{MATERIAL_PIPELINE_NAME, MagnificationStyle, MaterialKind, MaterialRequest};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext as Gl};

use crate::backend::GpuBackend;
use crate::backend::webgl::WebGl2Backend;
use crate::damage_region::DamageSet;
use crate::draw_cmd::{DrawCommand, RenderNodeId, RenderFrame, RenderTree};
use crate::frame::{Frame, FramePacket, FrameRenderMetadata};
use crate::render_list::DrawList;
use crate::renderer::RendererImpl;
use crate::utilities::{Color, Rect};

wasm_bindgen_test_configure!(run_in_browser);

const SIZE: u32 = 128;

/// A canvas and the renderer that draws to it.
struct Screen {
    gl: Gl,
    backend: WebGl2Backend,
    renderer: RendererImpl<WebGl2Backend>,
}

impl Screen {
    fn new() -> Self {
        let canvas: HtmlCanvasElement = web_sys::window()
            .expect("a window")
            .document()
            .expect("a document")
            .create_element("canvas")
            .expect("a canvas")
            .dyn_into()
            .expect("a canvas element");
        canvas.set_width(SIZE);
        canvas.set_height(SIZE);
        let backend = WebGl2Backend::new(canvas.clone()).expect("this browser has WebGL2");
        // The canvas hands out the context the backend already made.
        let gl = canvas
            .get_context("webgl2")
            .expect("a context")
            .expect("a context")
            .dyn_into()
            .expect("a WebGL2 context");
        let renderer = RendererImpl::new(&backend, WebGl2Backend::rgba8_unorm_format());
        Self { gl, backend, renderer }
    }

    fn show(&mut self, packet: &FramePacket) {
        let view = self.backend.surface_view();
        self.renderer.render_packet(&self.backend, &view, packet, false);
        assert_eq!(self.gl.get_error(), Gl::NO_ERROR, "WebGL accepted every call");
    }

    /// The pixel a viewer sees at (`x`, `y`) from the top left.
    fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        self.gl.bind_framebuffer(Gl::FRAMEBUFFER, None);
        let mut pixel = [0; 4];
        let row = (SIZE - 1 - y) as i32;
        self.gl
            .read_pixels_with_opt_u8_array(x as i32, row, 1, 1, Gl::RGBA, Gl::UNSIGNED_BYTE, Some(&mut pixel))
            .expect("read_pixels");
        pixel
    }

    fn assert_red_over_blue(&self, what: &str) {
        let (top, bottom) = (self.pixel(64, 40), self.pixel(64, 100));
        assert!(top[0] > 200 && top[2] < 60, "{what}: red above, got {top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "{what}: blue below, got {bottom:?}");
    }
}

fn fill(rect: Rect, color: Color) -> DrawCommand {
    DrawCommand::FillRect {
        rect,
        color,
        border_radius: [0.0; 4],
        border_width: [0.0; 4],
        border_color: Color::transparent(),
        outline_width: [0.0; 4],
        outline_color: Color::transparent(),
    }
}

fn record(tree: &RenderTree, node: RenderNodeId, commands: Vec<DrawCommand>) {
    tree.context(node)
        .expect("the node exists")
        .begin_recording()
        .expect("nothing else records")
        .commit(commands)
        .expect("the commands are valid");
}

fn metadata() -> FrameRenderMetadata {
    FrameRenderMetadata::new(1.0, 501, 1, 1, 1, DamageSet::new(SIZE, SIZE))
}

/// Red over blue, and in front of it a node at `opacity` whose material shows
/// what is behind it.
fn show_material(opacity: f32, configure: impl FnOnce(&mut MaterialRequest)) -> Screen {
    let tree = RenderTree::new();
    let side = SIZE as f32;
    let root = tree.add_root(Rect::new(0.0, 0.0, side, side)).expect("a root");
    let node = tree.add_child(root, Rect::new(16.0, 16.0, 96.0, 96.0)).expect("a node");
    record(
        &tree,
        root,
        vec![
            fill(Rect::new(0.0, 0.0, side, 64.0), Color::rgba8(255, 0, 0, 255)),
            fill(Rect::new(0.0, 64.0, side, 64.0), Color::rgba8(0, 0, 255, 255)),
        ],
    );
    // An identity filter: it shows the backdrop it was given, unchanged.
    let mut request = MaterialRequest::new(MaterialKind::BackdropFilter, [0.0, 0.0, 96.0, 96.0]);
    request.blur_radius = 0.0;
    request.saturation = 1.0;
    request.opacity = 1.0;
    request.corner_radii = [0.0; 4];
    configure(&mut request);
    record(
        &tree,
        node,
        vec![DrawCommand::DrawCustom {
            pipeline_name: Arc::from(MATERIAL_PIPELINE_NAME),
            data: Arc::from(request.encode_for_test()),
        }],
    );
    tree.set_opacity(node, opacity).expect("the node exists");
    let packet = FramePacket::from_v2_direct(
        RenderFrame {
            damage: vec![Rect::new(0.0, 0.0, side, side)],
            operations: tree.render_all(),
        },
        metadata(),
    )
    .expect("the scene lowers");
    let mut screen = Screen::new();
    screen.show(&packet);
    screen
}

#[wasm_bindgen_test]
fn a_backdrop_filter_keeps_its_backdrop_upright() {
    show_material(1.0, |_| {}).assert_red_over_blue("opaque");
    // A faded one is a group seeded with the frame behind it.
    show_material(0.5, |_| {}).assert_red_over_blue("faded");
}

#[wasm_bindgen_test]
fn a_blurred_backdrop_filter_keeps_its_backdrop_upright() {
    for blur in [4.0, 24.0] {
        show_material(1.0, |request| request.blur_radius = blur).assert_red_over_blue(&format!("blur {blur}"));
    }
}

#[wasm_bindgen_test]
fn a_magnifying_lens_shows_the_upright_backdrop() {
    for opacity in [1.0, 0.5] {
        let screen = show_material(opacity, |request| {
            request.kind = MaterialKind::Magnification;
            request.magnification = 1.25;
            request.bevel_radius = 10.0;
            request.bulge_strength = 0.15;
            request.magnification_style = MagnificationStyle::DEFAULT;
            request.tint = [0.0; 4];
            request.border_width = 0.0;
            request.shadow_color = [0.0; 4];
            request.shadow_blur = 0.0;
            request.elevation = 0.0;
            request.edge_lighting = 0.0;
            request.specular_highlight = 0.0;
            request.distortion_strength = 0.0;
            request.chromatic_aberration = 0.0;
        });
        screen.assert_red_over_blue(&format!("lens at opacity {opacity}"));
    }
}

#[wasm_bindgen_test]
fn an_opacity_group_is_upright_and_updates_in_place() {
    let tree = RenderTree::new();
    let side = SIZE as f32;
    let root = tree.add_root(Rect::new(0.0, 0.0, side, side)).expect("a root");
    let group = tree.add_child(root, Rect::new(80.0, 64.0, 32.0, 48.0)).expect("a group");
    tree.set_opacity(group, 0.5).expect("the group exists");
    record(
        &tree,
        group,
        vec![
            fill(Rect::new(0.0, 0.0, 32.0, 24.0), Color::rgba8(255, 0, 0, 255)),
            fill(Rect::new(0.0, 24.0, 32.0, 24.0), Color::rgba8(0, 0, 255, 255)),
        ],
    );
    let mut screen = Screen::new();
    let near = |actual: [u8; 4], expected: [u8; 4], what: &str| {
        let close = actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(close, "{what}: got {actual:?}, expected {expected:?}");
    };
    let all = vec![Rect::new(0.0, 0.0, side, side)];
    let operations = tree.render_all();
    let first = FramePacket::from_v2_direct(RenderFrame { damage: all, operations }, metadata()).expect("lowers");
    screen.show(&first);
    near(screen.pixel(96, 70), [128, 0, 0, 128], "red in the group's upper half");
    near(screen.pixel(96, 105), [0, 0, 128, 128], "blue in its lower half");
    near(screen.pixel(96, 20), [0; 4], "nothing where a turned group would be");

    let _ = tree.take_damage();
    tree.set_opacity(group, 0.25).expect("the group exists");
    let update = RenderFrame {
        damage: tree.take_damage(),
        operations: tree.render_all(),
    };
    let frame = Frame::new(DrawList::new(), SIZE, SIZE);
    let update = FramePacket::from_v2_direct_with_frame(update, metadata(), frame).expect("lowers");
    screen.show(&update);
    near(screen.pixel(96, 70), [64, 0, 0, 64], "the damaged region was cleared and redrawn");
    near(screen.pixel(96, 105), [0, 0, 64, 64], "in both halves");
    near(screen.pixel(20, 20), [0; 4], "the rest is untouched");
}
