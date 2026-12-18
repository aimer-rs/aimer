//! A fade group drawn under a damage region smaller than itself is only partly
//! drawn, so what it drew is no picture of the group and must never be stored.
//!
//! The renderer only repaints by region when nothing in the frame is a custom
//! pipeline, which a fade group always is (its marker), so this cannot be shown
//! through a whole frame. It is shown on the plan renderer directly.

use crate::AntiAlias;
use crate::backend::LoadOp;
use crate::damage_region::DamageSet;
use crate::draw_cmd::{Rect, RenderFrame};
use crate::frame::{FramePacket, FrameRenderMetadata};
use crate::persistent_target::{PersistentTargetKey, TargetValidity};
use crate::renderer::group_cache_tests::{Rig, assert_same, fresh, scene};
use crate::renderer::mask_group_tests::SIZE;

#[test]
fn a_group_drawn_under_a_smaller_region_is_never_stored() {
    let scene = scene();
    let mut rig = Rig::new(AntiAlias::Analytic);
    let mut damage = DamageSet::new(SIZE, SIZE);
    damage.mark_full();
    let packet = FramePacket::from_v2_direct(
        RenderFrame {
            damage: vec![Rect::new(0.0, 0.0, SIZE as f32, SIZE as f32)],
            operations: scene.tree.render_all(),
        },
        FrameRenderMetadata::new(1.0, 7, 1, 1, 1, damage),
    )
    .expect("lower the fade groups");
    let plan = packet.render_plan().expect("a direct plan");
    let key = PersistentTargetKey::new_with_resource(SIZE, SIZE, 1.0, 7, 1, 1, 1, TargetValidity::Valid);

    // Only the top-left corner of the group, frame after frame.
    for _ in 0..4 {
        rig.renderer.render_retained_plan_contents(
            &rig.backend,
            &rig.view,
            None,
            None,
            SIZE,
            SIZE,
            false,
            &packet.frame().draw_list,
            plan,
            1.0,
            key,
            false,
            LoadOp::Clear([0.0; 4]),
            Some((16, 16, 24, 24)),
        );
    }
    let stats = rig.renderer.group_cache_stats();
    assert_eq!(
        (stats.fills, stats.hits, stats.entries),
        (0, 0, 0),
        "a partly drawn group is no picture: {stats:?}"
    );

    // Drawn whole it is stored and used, and looks as it should.
    for _ in 0..4 {
        rig.renderer.render_retained_plan_contents(
            &rig.backend,
            &rig.view,
            None,
            None,
            SIZE,
            SIZE,
            false,
            &packet.frame().draw_list,
            plan,
            1.0,
            key,
            false,
            LoadOp::Clear([0.0; 4]),
            Some((0, 0, SIZE, SIZE)),
        );
    }
    let stats = rig.renderer.group_cache_stats();
    assert!(stats.fills == 1 && stats.hits >= 1, "{stats:?}");
    assert_same(&rig.read(), &fresh(&scene.tree), "drawn whole after partial draws");
}
