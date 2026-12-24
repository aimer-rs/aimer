pub mod animated;
pub mod animated_builder;
pub mod animated_paint;
pub mod animated_switcher;
pub mod container_transform;
pub mod expand_transform;
pub mod flight;
pub mod implicit_animation;
pub mod morph_transition;
pub mod shared_element;
pub mod ticker;
pub mod transition;

pub use animated::{Animated, AnimationEffect};
pub use animated_builder::AnimatedBuilder;
pub use animated_paint::{AnimatedPaint, PaintPresentation, PresentationClip};
pub use animated_switcher::AnimatedSwitcher;
pub use container_transform::{ContainerTransformFrame, ContainerTransformSpec, ElementBounds, StageSpans};
pub use expand_transform::ExpandSpec;
pub use flight::{Flight, FlightPaint, clear_flight, flight, set_flight};
pub use implicit_animation::ImplicitAnimatedBuilder;
pub use morph_transition::{MorphStyle, MorphTransition};
pub use shared_element::{
    CopyScope, SharedContent, SharedElement, SharedElementSnapshot, last_shared_element, last_shared_element_bounds,
    shared_element_bounds,
};
pub use ticker::Ticker;
pub use transition::{FadeTransition, RotationTransition, ScaleTransition, SlideTransition};

/// A stateful widget that counts the states of it that were mounted.
#[cfg(test)]
pub(crate) mod mount_probe {
    use aimer_widget::base::BuildContext;
    use aimer_widget::{AnyElement, Drawable, Element, EventElement, LayoutElement, Rebuildable, VisitorElement};

    pub(crate) struct Mounting(pub(crate) std::rc::Rc<std::cell::Cell<usize>>);
    struct MountingState(std::rc::Rc<std::cell::Cell<usize>>);
    struct MountingLeaf;

    impl aimer_widget::Widget for Mounting {
        fn to_element(self, ctx: &aimer_widget::base::BuildContext) -> aimer_widget::AnyElement {
            aimer_widget::StatefulElement::new_with_name::<Self, MountingState>(self, ctx, "Mounting", None)
                .0
                .boxed()
        }
    }

    impl aimer_widget::State<Mounting> for MountingState {
        fn create(widget: Mounting) -> Self {
            MountingState(widget.0)
        }

        fn on_mount(&mut self, _updater: aimer_widget::StateUpdater<Self>) {
            self.0.set(self.0.get() + 1);
        }

        fn build(
            _this: aimer_widget::StateView<Self>,
            _ctx: &aimer_widget::base::BuildContext,
        ) -> impl aimer_widget::Widget {
            MountingLeaf
        }
    }

    impl aimer_widget::Widget for MountingLeaf {
        fn to_element(self, _ctx: &BuildContext) -> AnyElement {
            Element::boxed(self)
        }
    }
    impl VisitorElement for MountingLeaf {}
    impl Element for MountingLeaf {
        fn name(&self) -> &'static str {
            "MountingLeaf"
        }
    }
    impl Drawable for MountingLeaf {
        fn update(&self, _ctx: &BuildContext) {}
    }
    impl LayoutElement for MountingLeaf {}
    impl EventElement for MountingLeaf {}
    impl Rebuildable for MountingLeaf {}

    pub(crate) fn context() -> BuildContext<'static> {
        static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
        let _guard = RUNTIME
            .get_or_init(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("test runtime")
            })
            .enter();
        let canvas = {
            let leaked: &'static aimer_canvas::InnerCanvas = Box::leak(Box::new(aimer_canvas::InnerCanvas::new()));
            aimer_canvas::FrameCanvas::new(leaked)
        };
        BuildContext::new(
            canvas,
            Default::default(),
            1.0,
            Default::default(),
            Default::default(),
            aimer_widget::base::WindowHandle::headless(Default::default(), 1.0),
            #[cfg(not(target_arch = "wasm32"))]
            tokio::runtime::Handle::current(),
        )
    }
}

#[cfg(test)]
pub(crate) mod test_frame_requester {
    use std::cell::Cell;

    aimer_tls::thread_local! {
        static REQUESTS: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn install() {
        static INSTALL: std::sync::Once = std::sync::Once::new();
        INSTALL.call_once(|| {
            aimer_events::window::set_redraw_requester(|| {
                REQUESTS.with(|requests| requests.set(requests.get() + 1));
            });
        });
    }

    pub(crate) fn reset() {
        REQUESTS.with(|requests| requests.set(0));
    }

    pub(crate) fn count() -> usize {
        REQUESTS.with(Cell::get)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod builder_tests;
