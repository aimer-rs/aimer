//! What one finger move of a selection costs in a region of many texts: finding what is
//! under the finger, then every text asking for its part of the selection, then the
//! order of the next frame.
//!
//! Run it as the framework is run while developing: `cargo bench --profile dev`.

use std::hint::black_box;
use std::rc::Rc;

use aimer_attribute::Bounds;
use aimer_events::pointer::PointerSource;
use aimer_text_selection::selectable::{SelectionCoordinator, TextGeometry};
use aimer_text_selection::session::{SelectionSession, SelectionSlot};
use aimer_text_selection::touch_hold::word_range_at;
use aimer_text_selection::{SelectionPoint, TextHitRegion};
use aimer_widget::PointerKey;
use aimer_widget::base::{Color, WindowHandle};
use criterion::{Criterion, criterion_group, criterion_main};

const LINE: &str = "a line of text that is selected by a finger";

struct Region {
    session: Rc<SelectionSession>,
    texts: Vec<(Rc<SelectionSlot>, Rc<TextGeometry>)>,
}

fn region(count: usize) -> Region {
    let window = WindowHandle::headless(winit::dpi::PhysicalSize::new(400, 800), 1.0);
    let session = SelectionSession::new(
        window.clone(),
        Rc::new(SelectionCoordinator::default()),
        Color::Rgba(51, 153, 255, 96),
    );
    let texts = (0..count)
        .map(|row| {
            let top = row as f32 * 20.0;
            let geometry = Rc::new(TextGeometry::new(window.clone()));
            geometry.bounds.save(0.0, top, LINE.len() as f32 * 8.0, 20.0);
            *geometry.regions.borrow_mut() = (0..LINE.len())
                .map(|at| TextHitRegion::new(at..at + 1, Bounds::new(at as f32 * 8.0, top, 8.0, 20.0)))
                .collect();
            let slot = session.register(LINE, Rc::downgrade(&geometry) as _);
            (slot, geometry)
        })
        .collect();
    Region { session, texts }
}

fn drag(criterion: &mut Criterion) {
    let finger = PointerKey::new(PointerSource::Touch, 0);
    // Runs nothing a drag runs, on the same machine at the same time.
    criterion.bench_function("control/word_under_a_hold", |bench| {
        bench.iter(|| {
            for at in 0..LINE.len() {
                black_box(word_range_at(black_box(LINE), at));
            }
        })
    });
    for count in [50, 1000] {
        let region = region(count);
        for (slot, _) in &region.texts {
            slot.stamp();
        }
        region.session.begin_frame();
        region
            .session
            .begin(SelectionPoint::new(Rc::clone(&region.texts[0].0), 0), finger);
        let mut step = 0usize;
        criterion.bench_function(&format!("drag/{count}_texts"), |bench| {
            bench.iter(|| {
                step += 1;
                let row = (step * 7) % count;
                let (x, y) = ((step * 13 % 340) as f32, row as f32 * 20.0 + 9.0);
                black_box(region.session.extend_to_position(x, y, finger));
                for (slot, _) in &region.texts {
                    slot.stamp();
                    black_box(slot.selected_range());
                }
                region.session.begin_frame();
            })
        });
        region.session.clear();
    }
}

criterion_group!(benches, drag);
criterion_main!(benches);
