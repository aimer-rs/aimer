//! A fade group whose content has not changed is drawn once and composited from
//! a stored texture after that, wherever it is and at whatever opacity.

use std::sync::Arc;

use super::mask_group_tests::{SIZE, disc, near, pixel, record};
use crate::AntiAlias;
use crate::backend::{metal::MetalBackend, *};
use crate::damage_region::DamageSet;
use crate::draw_cmd::{DrawCommand, FADE_MASK_PIPELINE_NAME, Rect, RenderFrame, RenderNodeId, RenderTree};
use crate::frame::{Frame, FramePacket, FrameRenderMetadata};
use crate::pipeline::material::{
    GradientShape, MATERIAL_PIPELINE_NAME, MaterialGradient, MaterialKind, MaterialRequest,
};
use crate::render_list::DrawList;
use crate::renderer::RendererImpl;
use crate::utilities::Color;

fn marker() -> DrawCommand {
    DrawCommand::DrawCustom {
        pipeline_name: Arc::from(FADE_MASK_PIPELINE_NAME),
        data: Arc::from(Vec::new()),
    }
}

/// Opaque on the left, transparent on the right, over a `width` by `height` box.
fn alpha_ramp(width: f32, height: f32) -> DrawCommand {
    let mut request = MaterialRequest::new(MaterialKind::Gradient, [0.0, 0.0, width, height]);
    request.opacity = 1.0;
    request.corner_radii = [0.0; 4];
    request.gradient = MaterialGradient {
        shape: GradientShape::Linear,
        geometry: [0.0, 0.0, width, 0.0],
        stop_count: 2,
        ..MaterialGradient::default()
    };
    request.gradient.colors[0] = MaterialGradient::pack_color([255, 0, 0, 255]);
    request.gradient.colors[1] = MaterialGradient::pack_color([255, 0, 0, 0]);
    request.gradient.offsets[1] = 1.0;
    DrawCommand::DrawCustom {
        pipeline_name: Arc::from(MATERIAL_PIPELINE_NAME),
        data: Arc::from(request.encode_for_test()),
    }
}

/// A renderer that lives across frames, as the app's does.
pub(in crate::renderer) struct Rig {
    pub(in crate::renderer) backend: MetalBackend,
    pub(in crate::renderer) renderer: RendererImpl<MetalBackend>,
    target: <MetalBackend as GpuBackend>::Texture,
    pub(in crate::renderer) view: <MetalBackend as GpuBackend>::TextureView,
}

impl Rig {
    pub(in crate::renderer) fn new(antialiasing: AntiAlias) -> Self {
        let backend = MetalBackend::new().expect("group cache tests require Metal");
        let format = <MetalBackend as GpuBackend>::rgba8_unorm_format();
        let target = backend.create_texture(&TextureDescriptor {
            label: None,
            size: (SIZE, SIZE, 1),
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: vec![TextureUsage::RenderAttachment, TextureUsage::CopySrc],
        });
        let view = backend.create_texture_view(&target, "group cache pixels");
        let renderer = RendererImpl::<MetalBackend>::with_antialiasing(&backend, format, antialiasing);
        Self {
            backend,
            renderer,
            target,
            view,
        }
    }

    /// Renders `tree` as a whole new frame; returns its pixels and how many
    /// command buffers the render submitted.
    fn frame(&mut self, tree: &RenderTree) -> (Vec<u8>, u64) {
        let mut damage = DamageSet::new(SIZE, SIZE);
        damage.mark_full();
        let painted = Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32);
        let packet = FramePacket::from_v2_direct_with_frame(
            RenderFrame {
                damage: vec![painted],
                operations: tree.render_all(),
            },
            FrameRenderMetadata::new(1.0, 7, 1, 1, 1, damage),
            Frame::new(DrawList::new(), SIZE, SIZE),
        )
        .expect("lower the fade groups");
        let before = self.backend.submitted_command_buffers();
        self.renderer.render_packet(&self.backend, &self.view, &packet, false);
        let submitted = self.backend.submitted_command_buffers() - before;
        (self.read(), submitted)
    }

    pub(in crate::renderer) fn read(&self) -> Vec<u8> {
        let row = (SIZE * 4).div_ceil(256) * 256;
        let readback = self.backend.create_buffer(&BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(SIZE),
            usage: vec![BufferUsage::CopyDst, BufferUsage::MapRead],
        });
        let mut encoder = self.backend.create_command_encoder("group cache readback");
        self.backend.copy_texture_to_buffer(
            &mut encoder,
            &TexelCopyTextureInfo {
                texture: &self.target,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &TexelCopyBufferInfo {
                buffer: &readback,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(SIZE),
                },
            },
            Extent3d {
                width: SIZE,
                height: SIZE,
                depth_or_array_layers: 1,
            },
        );
        self.backend.submit(encoder);
        let padded = self.backend.read_buffer(&readback, u64::from(row) * u64::from(SIZE));
        let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
        for line in padded.chunks(row as usize).take(SIZE as usize) {
            pixels.extend_from_slice(&line[..(SIZE * 4) as usize]);
        }
        pixels
    }
}

pub(in crate::renderer) struct Scene {
    pub(in crate::renderer) tree: RenderTree,
    faded: RenderNodeId,
    content: RenderNodeId,
}

/// root -> faded (16,16, 64x64, alpha ramp) -> green disc (8,8, 48x48).
pub(in crate::renderer) fn scene() -> Scene {
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    let faded = tree.add_child(root, Rect::new(16.0, 16.0, 64.0, 64.0)).unwrap();
    let content = tree.add_child(faded, Rect::new(8.0, 8.0, 48.0, 48.0)).unwrap();
    record(&tree, faded, vec![marker(), alpha_ramp(64.0, 64.0)]);
    record(
        &tree,
        content,
        vec![disc(Rect::new(0.0, 0.0, 48.0, 48.0), Color::rgba8(0, 255, 0, 255))],
    );
    Scene { tree, faded, content }
}

/// What a renderer with no history draws for `tree`.
pub(in crate::renderer) fn fresh(tree: &RenderTree) -> Vec<u8> {
    Rig::new(AntiAlias::Analytic).frame(tree).0
}

pub(in crate::renderer) fn assert_same(actual: &[u8], expected: &[u8], what: &str) {
    assert_eq!(actual.len(), expected.len());
    for (index, (a, e)) in actual.iter().zip(expected).enumerate() {
        assert!(
            a.abs_diff(*e) <= 1,
            "{what}: pixel ({}, {}) channel {}: {a} vs {e}",
            (index / 4) as u32 % SIZE,
            (index / 4) as u32 / SIZE,
            index % 4
        );
    }
}

#[test]
fn a_group_that_stays_the_same_is_drawn_once_and_then_composited_from_the_cache() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    let (first, first_cost) = rig.frame(&scene.tree);
    let mut last_cost = first_cost;
    let mut last = first.clone();
    for _ in 0..4 {
        let (pixels, cost) = rig.frame(&scene.tree);
        last_cost = cost;
        last = pixels;
    }
    assert_same(&last, &first, "the cached frame looks like the drawn one");
    let stats = rig.renderer.group_cache_stats();
    assert!(stats.fills >= 1, "the group was stored: {stats:?}");
    assert!(stats.hits >= 1, "and later frames used it: {stats:?}");
    assert!(
        last_cost < first_cost,
        "a cached frame takes fewer command buffers ({last_cost}) than a drawn one ({first_cost})"
    );
}

#[test]
fn a_moved_group_still_hits_and_looks_like_a_fresh_render() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    for _ in 0..4 {
        rig.frame(&scene.tree);
    }
    let hits = rig.renderer.group_cache_stats().hits;
    scene
        .tree
        .set_bounds(scene.faded, Rect::new(40.0, 24.0, 64.0, 64.0))
        .unwrap();
    let (moved, _) = rig.frame(&scene.tree);
    assert!(
        rig.renderer.group_cache_stats().hits > hits,
        "moving a group by whole pixels does not change what is in it"
    );
    assert_same(&moved, &fresh(&scene.tree), "moved");
}

#[test]
fn a_changed_child_is_drawn_again() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    for _ in 0..4 {
        rig.frame(&scene.tree);
    }
    record(
        &scene.tree,
        scene.content,
        vec![disc(Rect::new(0.0, 0.0, 48.0, 48.0), Color::rgba8(255, 0, 255, 255))],
    );
    let (changed, _) = rig.frame(&scene.tree);
    // x = 40 is inside the disc, 24 of the ramp's 64 pixels in: alpha 0.625.
    near(pixel(&changed, 40, 48), [159, 0, 159, 159], 10, "the new colour shows");
    assert_same(&changed, &fresh(&scene.tree), "changed child");
}

#[test]
fn the_opacity_of_a_cached_group_still_applies() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    for _ in 0..4 {
        rig.frame(&scene.tree);
    }
    let hits = rig.renderer.group_cache_stats().hits;
    scene.tree.set_opacity(scene.faded, 0.5).unwrap();
    let (faint, _) = rig.frame(&scene.tree);
    assert!(
        rig.renderer.group_cache_stats().hits > hits,
        "opacity is not part of what is cached"
    );
    assert_same(&faint, &fresh(&scene.tree), "half opacity");
}

#[test]
fn a_group_that_changes_every_frame_is_never_stored() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    for frame in 0..6u8 {
        record(
            &scene.tree,
            scene.content,
            vec![disc(
                Rect::new(0.0, 0.0, 48.0, 48.0),
                Color::rgba8(frame * 40, 255, 0, 255),
            )],
        );
        rig.frame(&scene.tree);
    }
    let stats = rig.renderer.group_cache_stats();
    assert_eq!(
        (stats.fills, stats.hits),
        (0, 0),
        "animated content costs no copies: {stats:?}"
    );
}

#[test]
fn the_cache_works_with_multisampling_too() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Msaa4x);
    let (first, _) = rig.frame(&scene.tree);
    let mut last = first.clone();
    for _ in 0..4 {
        last = rig.frame(&scene.tree).0;
    }
    assert!(rig.renderer.group_cache_stats().hits >= 1);
    assert_same(&last, &first, "msaa cached frame");
}

#[test]
fn a_group_moved_by_part_of_a_pixel_is_drawn_again_and_correctly() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    for _ in 0..4 {
        rig.frame(&scene.tree);
    }
    let hits = rig.renderer.group_cache_stats().hits;
    scene
        .tree
        .set_bounds(scene.faded, Rect::new(40.5, 24.25, 64.0, 64.0))
        .unwrap();
    let (moved, _) = rig.frame(&scene.tree);
    assert_eq!(
        rig.renderer.group_cache_stats().hits,
        hits,
        "the picture was drawn for another sub-pixel position, so it is not reused"
    );
    assert_same(&moved, &fresh(&scene.tree), "sub-pixel move");
}

#[test]
fn a_picture_of_a_group_that_went_away_is_dropped() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    for _ in 0..4 {
        rig.frame(&scene.tree);
    }
    let held = rig.renderer.group_cache_stats();
    assert_eq!(held.entries, 1, "{held:?}");
    assert!(held.bytes > 0, "{held:?}");

    let empty = RenderTree::new();
    empty.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    for _ in 0..300 {
        rig.frame(&empty);
    }
    let gone = rig.renderer.group_cache_stats();
    assert_eq!((gone.entries, gone.bytes), (0, 0), "{gone:?}");
}

/// A row of `COUNT` fade groups, each with a disc inside.
fn many_groups() -> (RenderTree, Vec<RenderNodeId>, Vec<RenderNodeId>) {
    const COUNT: usize = 20;
    let tree = RenderTree::new();
    let root = tree.add_root(Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)).unwrap();
    let (mut faded, mut contents) = (Vec::new(), Vec::new());
    for index in 0..COUNT {
        let (column, row) = ((index % 5) as f32, (index / 5) as f32);
        let group = tree
            .add_child(root, Rect::new(2.0 + column * 25.0, 2.0 + row * 25.0, 22.0, 22.0))
            .unwrap();
        let content = tree.add_child(group, Rect::new(2.0, 2.0, 18.0, 18.0)).unwrap();
        record(&tree, group, vec![marker(), alpha_ramp(22.0, 22.0)]);
        record(
            &tree,
            content,
            vec![disc(Rect::new(0.0, 0.0, 18.0, 18.0), Color::rgba8(0, 255, 0, 255))],
        );
        faded.push(group);
        contents.push(content);
    }
    (tree, faded, contents)
}

/// Prints what twenty fade groups cost per frame while their content changes
/// every frame (every frame draws them, which is what each frame cost before
/// there was a cache), while it stands still, and while the groups scroll.
///
/// ```text
/// cargo nextest run -p aimer_cupid group_cache_cost --run-ignored only --no-capture
/// ```
#[test]
#[ignore = "measurement; run with --run-ignored only --no-capture"]
fn group_cache_cost() {
    use aimer_time::Instant;
    const FRAMES: usize = 200;

    type Step<'a> = &'a dyn Fn(usize, &RenderTree, &[RenderNodeId], &[RenderNodeId]);
    let measure = |label: &str, step: Step| {
        let (tree, faded, contents) = many_groups();
        let mut rig = Rig::new(AntiAlias::Analytic);
        for frame in 0..8 {
            step(frame, &tree, &faded, &contents);
            rig.frame(&tree);
        }
        let mut times = Vec::new();
        let mut buffers = 0;
        for frame in 8..8 + FRAMES {
            step(frame, &tree, &faded, &contents);
            let start = Instant::now();
            let (_, submitted) = rig.frame(&tree);
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            buffers += submitted;
        }
        times.sort_by(|a, b| a.total_cmp(b));
        let stats = rig.renderer.group_cache_stats();
        println!(
            "{label:<26} median {:>6.2} ms   p95 {:>6.2} ms   {:>5.1} command buffers/frame   hits {:>5}  fills {:>3}",
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            buffers as f64 / FRAMES as f64,
            stats.hits,
            stats.fills,
        );
    };

    // The content of every group is re-recorded each frame: nothing can be reused.
    measure("content changes each frame", &|frame, tree, _, contents| {
        for &content in contents {
            record(
                tree,
                content,
                vec![disc(
                    Rect::new(0.0, 0.0, 18.0, 18.0),
                    Color::rgba8((frame % 200) as u8, 255, 0, 255),
                )],
            );
        }
    });
    measure("content stands still", &|_, _, _, _| {});
    // Every group moves by a whole pixel each frame, as a scrolling page does.
    measure("groups scroll", &|frame, tree, faded, _| {
        for (index, &group) in faded.iter().enumerate() {
            let (column, row) = ((index % 5) as f32, (index / 5) as f32);
            tree.set_bounds(
                group,
                Rect::new(2.0 + column * 25.0, 2.0 + row * 25.0 + (frame % 20) as f32, 22.0, 22.0),
            )
            .unwrap();
        }
    });
}
