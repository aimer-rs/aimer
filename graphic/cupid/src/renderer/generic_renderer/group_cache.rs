//! Fade groups that stand still are drawn once.
//!
//! A fade group (a child shown through the alpha of its parent, which is how a
//! widget is clipped to a shape) is drawn into two offscreen targets and
//! composited, which is a few render passes for every group on every frame it is
//! on screen. A page of thirty of them spends the GPU on the same pixels sixty
//! times a second while it scrolls.
//!
//! What a fade group draws does not depend on where it is or how opaque it is:
//! its content, scaled by its alpha, is the same picture when the group moves a
//! whole number of pixels or fades in and out. So that picture is kept. The
//! first frame a group is seen it is drawn as always, and its key (everything its
//! pixels depend on, relative to the group's own corner) is remembered. When the
//! key is unchanged on the next frame the finished picture is copied out of the
//! shared group target into a texture of the group's own; every frame after that
//! composites that texture and records no pass for the group's content at all.
//!
//! Waiting for a second sighting before copying means content that changes every
//! frame, an animation for instance, is never copied and so costs what it always
//! did.
//!
//! The cache is conservative: a group is only eligible when
//!
//! * the damage region covers all of it, since a group drawn under a smaller
//!   region is only partly drawn;
//! * it holds no other group, and sits in no mask or morph;
//! * nothing in it reads the backdrop, an external texture or an application
//!   effect, each of which can change with nothing in the key changing.

use std::sync::Arc;

use aimer_alloc::{HashMap, HashSet};

use crate::backend::{Extent3d, GpuBackend, Origin3d, TexelCopyTextureInfo, TextureAspect};
use crate::damage_region::DamageRect;
use crate::draw_cmd::{DrawCommand as V2DrawCommand, FADE_MASK_PIPELINE_NAME};
use crate::frame::{RetainedRenderOperation, RetainedRenderOperationKind};
use crate::persistent_target::{PersistentTargetGeneric, PersistentTargetKey, TargetEnsureResult};
use crate::pipeline::material::MATERIAL_PIPELINE_NAME;

use super::{ActiveOpacityGroup, GroupCacheStats, MaskRole, Renderer, opacity_group_region};

/// Most bytes of group pictures kept.
const BUDGET_BYTES: u64 = 64 * 1024 * 1024;
/// Frames a group may go unseen before its picture is dropped.
const IDLE_PASSES: u64 = 240;

/// What the cache did with a fade group that is about to be drawn.
pub(super) enum Step {
    /// It was composited from its stored picture; the operations up to and
    /// including the one at this index are done.
    Hit { end: usize },
    /// Draw it as usual; its picture is stored when it is finished.
    Fill,
    /// Draw it as usual.
    Draw,
}

enum Lookup {
    Hit,
    Fill,
    Miss,
}

struct Entry<B: GpuBackend> {
    /// What the pixels depend on, as numbers.
    words: Vec<u64>,
    /// The commands the pixels were drawn from. Held, not just compared, so an
    /// address cannot be taken for the same commands after they were freed.
    commands: Vec<Arc<[V2DrawCommand]>>,
    /// The resource identity the texture was made for.
    key: PersistentTargetKey,
    target: PersistentTargetGeneric<B>,
    bind_group: Option<B::BindGroup>,
    /// Whether `target` holds the picture `words` and `commands` describe.
    filled: bool,
    bytes: u64,
    last_used: u64,
}

/// The stored pictures of fade groups, by element.
pub(super) struct GroupCache<B: GpuBackend> {
    entries: HashMap<u64, Entry<B>>,
    /// Frames started, which is the clock entries age by.
    pass: u64,
    bytes: u64,
    hits: u64,
    fills: u64,
    /// The group whose finished picture is to be stored, if it is drawn now.
    capturing: Option<u64>,
    /// Scratch for the group being looked at, reused so a frame allocates nothing
    /// once these have grown.
    words: Vec<u64>,
    commands: Vec<Arc<[V2DrawCommand]>>,
}

impl<B: GpuBackend> Default for GroupCache<B> {
    fn default() -> Self {
        Self {
            entries: HashMap::default(),
            pass: 0,
            bytes: 0,
            hits: 0,
            fills: 0,
            capturing: None,
            words: Vec::new(),
            commands: Vec::new(),
        }
    }
}

impl<B: GpuBackend> GroupCache<B> {
    pub(super) fn stats(&self) -> GroupCacheStats {
        GroupCacheStats {
            hits: self.hits,
            fills: self.fills,
            entries: self.entries.values().filter(|entry| entry.filled).count(),
            bytes: self.bytes,
        }
    }

    /// Starts a frame and drops the pictures of groups that went away. Every
    /// frame calls it, with or without a group in it, so that a group that is
    /// gone for good is noticed.
    pub(super) fn begin_frame(&mut self) {
        self.pass = self.pass.wrapping_add(1);
        self.capturing = None;
        if self.entries.is_empty() {
            return;
        }
        let pass = self.pass;
        let mut freed = 0;
        self.entries.retain(|_, entry| {
            let keep = pass.wrapping_sub(entry.last_used) <= IDLE_PASSES;
            if !keep {
                freed += entry.bytes;
            }
            keep
        });
        self.bytes -= freed;
    }

    /// Compares the group in the scratch buffers with what is stored for it.
    fn lookup(&mut self, element: u64, key: PersistentTargetKey) -> Lookup {
        let pass = self.pass;
        let Some(entry) = self.entries.get_mut(&element) else {
            self.entries.insert(
                element,
                Entry {
                    words: self.words.clone(),
                    commands: self.commands.clone(),
                    key,
                    target: PersistentTargetGeneric::default(),
                    bind_group: None,
                    filled: false,
                    bytes: 0,
                    last_used: pass,
                },
            );
            return Lookup::Miss;
        };
        entry.last_used = pass;
        let same = entry.key == key
            && entry.words == self.words
            && entry.commands.len() == self.commands.len()
            && entry
                .commands
                .iter()
                .zip(&self.commands)
                .all(|(held, seen)| Arc::ptr_eq(held, seen));
        if same {
            return if entry.filled { Lookup::Hit } else { Lookup::Fill };
        }
        entry.key = key;
        entry.words.clone_from(&self.words);
        entry.commands.clone_from(&self.commands);
        entry.filled = false;
        Lookup::Miss
    }

    /// Drops the least recently used pictures, but not `keep`, until the rest fit.
    fn enforce_budget(&mut self, keep: u64) {
        while self.bytes > BUDGET_BYTES {
            let Some(oldest) = self
                .entries
                .iter()
                .filter(|(element, entry)| **element != keep && entry.bytes > 0)
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(element, _)| *element)
            else {
                return;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes -= entry.bytes;
            }
        }
    }
}

/// Fills `words` and `commands` with everything the pixels of the fade group at
/// `operations[begin]` depend on, relative to the group's own corner, and returns
/// the index of its end, or `None` when the group may not be cached.
fn describe_fade_group(
    operations: &[&RetainedRenderOperation],
    begin: usize,
    bounds: DamageRect,
    device_scale: f32,
    is_srgb: bool,
    words: &mut Vec<u64>,
    commands: &mut Vec<Arc<[V2DrawCommand]>>,
) -> Option<usize> {
    words.clear();
    commands.clear();
    let scale = f64::from(device_scale);
    let (origin_x, origin_y) = (f64::from(bounds.x), f64::from(bounds.y));
    words.extend([
        u64::from(bounds.width),
        u64::from(bounds.height),
        u64::from(device_scale.to_bits()),
        u64::from(is_srgb),
    ]);
    let RetainedRenderOperationKind::OpacityGroupBegin { element, .. } = &operations[begin].kind
    else {
        return None;
    };
    for (offset, operation) in operations[begin + 1..].iter().enumerate() {
        match &operation.kind {
            // A group inside it would be composited in between.
            RetainedRenderOperationKind::OpacityGroupBegin { .. } => return None,
            RetainedRenderOperationKind::OpacityGroupEnd { element: ended } => {
                return (ended == element).then_some(begin + 1 + offset);
            }
            RetainedRenderOperationKind::LocalV2(item) => {
                if !item.commands.iter().all(command_is_deterministic) {
                    return None;
                }
                commands.push(Arc::clone(&item.commands));
                words.extend([
                    item.element.get(),
                    item.revision,
                    ((f64::from(item.origin.0) * scale) - origin_x).to_bits(),
                    ((f64::from(item.origin.1) * scale) - origin_y).to_bits(),
                    // What the item shows of itself, in the group's pixels.
                    u64::from(operation.bounds.x.wrapping_sub(bounds.x)),
                    u64::from(operation.bounds.y.wrapping_sub(bounds.y)),
                    u64::from(operation.bounds.width),
                    u64::from(operation.bounds.height),
                ]);
                for column in item.transform.cols {
                    words.extend(column.map(|value| u64::from(value.to_bits())));
                }
                match item.clip {
                    None => words.push(0),
                    Some(clip) => words.extend([
                        1,
                        ((f64::from(clip.x) * scale) - origin_x).to_bits(),
                        ((f64::from(clip.y) * scale) - origin_y).to_bits(),
                        (f64::from(clip.width) * scale).to_bits(),
                        (f64::from(clip.height) * scale).to_bits(),
                    ]),
                }
                words.extend(item.clip_radius.map(|radius| u64::from(radius.to_bits())));
            }
        }
    }
    None
}

/// Whether drawing `command` again would draw the same pixels.
///
/// Anything that reads state outside the item (an external texture, an
/// application effect that may animate on its own) is left out; so is a custom
/// pipeline this module does not know.
fn command_is_deterministic(command: &V2DrawCommand) -> bool {
    match command {
        V2DrawCommand::DrawExternalTexture { .. } => false,
        V2DrawCommand::DrawCustom { pipeline_name, .. } => {
            pipeline_name.as_ref() == FADE_MASK_PIPELINE_NAME
                || pipeline_name.as_ref() == MATERIAL_PIPELINE_NAME
        }
        _ => true,
    }
}

impl<B: GpuBackend> Renderer<B> {
    /// Decides what to do with the fade group beginning at `operations[begin]`,
    /// and composites it from its stored picture if it has one.
    ///
    /// `groups` are the groups open around it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fade_group_cache_step(
        &mut self,
        backend: &B,
        operations: &[&RetainedRenderOperation],
        begin: usize,
        opacity: f32,
        bounds: DamageRect,
        groups: &[ActiveOpacityGroup<B>],
        seeded_groups: &HashSet<u64>,
        morph_open: bool,
        region: DamageRect,
        device_scale: f32,
        is_srgb: bool,
        width: u32,
        height: u32,
        view: &B::TextureView,
        resolve_target: Option<&B::TextureView>,
        opacity_target_key: PersistentTargetKey,
    ) -> Step {
        self.group_cache.capturing = None;
        let RetainedRenderOperationKind::OpacityGroupBegin { element, .. } = operations[begin].kind
        else {
            return Step::Draw;
        };
        if morph_open
            || bounds.width == 0
            || bounds.height == 0
            || seeded_groups.contains(&element)
            || groups.iter().any(|group| group.mask != MaskRole::None)
            // Only a group drawn whole is a picture of the whole group.
            || opacity_group_region(region, groups, bounds) != Some(bounds)
        {
            return Step::Draw;
        }
        let cache = &mut self.group_cache;
        let Some(end) = describe_fade_group(
            operations,
            begin,
            bounds,
            device_scale,
            is_srgb,
            &mut cache.words,
            &mut cache.commands,
        ) else {
            return Step::Draw;
        };
        let key = opacity_target_key.with_size(bounds.width, bounds.height);
        match cache.lookup(element, key) {
            Lookup::Miss => Step::Draw,
            Lookup::Fill => {
                cache.capturing = Some(element);
                Step::Fill
            }
            Lookup::Hit => {
                let Some(bind_group) = cache
                    .entries
                    .get(&element)
                    .and_then(|entry| entry.bind_group.clone())
                else {
                    return Step::Draw;
                };
                cache.hits += 1;
                self.composite_cached_group(
                    backend,
                    element,
                    opacity,
                    bounds,
                    bind_group,
                    groups,
                    view,
                    resolve_target,
                    is_srgb,
                    width,
                    height,
                );
                Step::Hit { end }
            }
        }
    }

    /// Composites a stored picture into the group around it, or the frame.
    #[allow(clippy::too_many_arguments)]
    fn composite_cached_group(
        &mut self,
        backend: &B,
        element: u64,
        opacity: f32,
        bounds: DamageRect,
        bind_group: B::BindGroup,
        groups: &[ActiveOpacityGroup<B>],
        view: &B::TextureView,
        resolve_target: Option<&B::TextureView>,
        is_srgb: bool,
        width: u32,
        height: u32,
    ) {
        let (parent_view, parent_resolve, parent_origin, parent_width, parent_height) =
            groups.last().map_or_else(
                || (view.clone(), resolve_target.cloned(), (0, 0), width, height),
                |parent| {
                    (
                        parent.render_view.clone(),
                        parent.resolve_target.clone(),
                        (parent.bounds.x, parent.bounds.y),
                        parent.bounds.width,
                        parent.bounds.height,
                    )
                },
            );
        if let Some(parent) = groups.last() {
            self.materialize_clear(backend, parent);
        }
        // Only what composite_opacity_group reads is real: the picture's bind
        // group, where it goes and how opaque it is.
        let picture = ActiveOpacityGroup {
            element,
            mask: MaskRole::None,
            morph_source: None,
            sample_view: parent_view.clone(),
            opacity,
            bounds,
            depth: 0,
            bind_group,
            render_view: parent_view.clone(),
            resolve_target: None,
            seeded: false,
            clear_pending: std::cell::Cell::new(false),
        };
        self.composite_opacity_group(
            backend,
            &picture,
            &parent_view,
            parent_resolve.as_ref(),
            parent_origin,
            parent_width,
            parent_height,
            is_srgb,
            DamageRect::new(
                bounds.x - parent_origin.0,
                bounds.y - parent_origin.1,
                bounds.width,
                bounds.height,
            ),
            false,
        );
    }

    /// Stores the finished picture of `content`, the content target of a fade
    /// group after the alpha was applied to it, if the cache asked for it.
    pub(super) fn store_fade_group(
        &mut self,
        backend: &B,
        content: &ActiveOpacityGroup<B>,
        opacity_target_key: PersistentTargetKey,
    ) {
        if self.group_cache.capturing.take() != Some(content.element) {
            return;
        }
        // Glyphs not yet in the atlas are drawn as nothing, and drawn properly
        // once they are, with nothing in the key to say so.
        if self.has_postponed_text_preparation() {
            return;
        }
        let (width, height) = (content.bounds.width, content.bounds.height);
        let key = opacity_target_key.with_size(width, height);
        let Some(source) = self.opacity_group_targets[content.depth]
            .target
            .texture()
            .cloned()
        else {
            return;
        };
        let format = self.format;
        let Some(entry) = self.group_cache.entries.get_mut(&content.element) else {
            return;
        };
        let result = entry.target.ensure(backend, format, key);
        if result == TargetEnsureResult::Unavailable {
            return;
        }
        let bytes = u64::from(width) * u64::from(height) * 4;
        if matches!(
            result,
            TargetEnsureResult::Created | TargetEnsureResult::Recreated
        ) {
            let target_view = entry
                .target
                .view()
                .expect("an ensured target has a view");
            entry.bind_group = Some(
                self.image_pipeline
                    .as_ref()
                    .expect("opacity groups require the image pipeline")
                    .create_external_bind_group(backend, target_view),
            );
            self.group_cache.bytes = self.group_cache.bytes - entry.bytes + bytes;
            entry.bytes = bytes;
        }
        let Some(destination) = entry.target.texture() else {
            return;
        };
        let mut encoder = backend.create_command_encoder("cupid store fade group");
        backend.copy_texture_to_texture(
            &mut encoder,
            &TexelCopyTextureInfo {
                texture: &source,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            &TexelCopyTextureInfo {
                texture: destination,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: TextureAspect::All,
            },
            Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        backend.submit(encoder);
        entry.target.mark_valid();
        entry.key = key;
        entry.filled = true;
        self.group_cache.fills += 1;
        self.group_cache.enforce_budget(content.element);
    }
}
