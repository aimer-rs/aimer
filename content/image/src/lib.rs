#![doc = include_str!("../README.md")]

mod built;
mod cache;
mod decode;
#[cfg(not(target_arch = "wasm32"))]
mod disk;
mod element;
#[cfg(not(target_arch = "wasm32"))]
mod frame_channel;
mod gif;
mod image_core;
mod load;
mod source;
mod widget;

pub use built::{ImagePhase, ImageState};
pub use cache::{ImageCache, ImageCacheBudget, ImageCacheStats};
#[cfg(not(target_arch = "wasm32"))]
pub use disk::DiskCacheConfig;
pub use gif::{GifController, GifLoops, GifOptions};
pub use source::{DecodeSize, ImageSource};
pub use widget::{Image, RequiredSource};

#[cfg(test)]
mod test_support {
    use aimer_attribute::{BoxConstraint, Vec2d};
    use aimer_canvas::{FrameCanvas, InnerCanvas};
    use aimer_widget::base::{BuildContext, ResolvedSize, WindowHandle};

    /// A headless 32x32 context on a current-thread runtime.
    pub(crate) fn context() -> BuildContext<'static> {
        aimer_tls::thread_local! {
            static RUNTIME: tokio::runtime::Runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the test runtime builds");
        }
        let handle = RUNTIME.with(|runtime| runtime.handle().clone());
        let _guard = handle.enter();
        let inner = Box::leak(Box::new(InnerCanvas::new()));
        let mut context = BuildContext::new(
            FrameCanvas::new(inner),
            ResolvedSize {
                width: 32.0,
                height: 32.0,
            },
            1.0,
            Vec2d::default(),
            Vec2d::default(),
            WindowHandle::headless(Default::default(), 1.0),
            handle.clone(),
        );
        context.box_constraint = BoxConstraint {
            min_width: 0.0,
            min_height: 0.0,
            max_width: 32.0,
            max_height: 32.0,
        };
        context
    }
}
