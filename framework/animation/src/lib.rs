extern crate self as aimer_animation;

pub mod control;
#[path = "layout/transition.rs"]
pub mod layout;
mod local_cell;
pub mod primitives;
pub mod widgets;

// Core primitives
// Animation orchestration
#[doc(hidden)]
pub use control::PlaybackWatch;
pub use control::{
    AnimationController, AnimationStatus, DEFAULT_MAX_DT, Keyframe, KeyframeAnimation, KeyframeBuilder, KeyframeError,
    KeyframeTimeline, KeyframeTrack, ParallelAnimation, SdfAnimation, SdfFrame, SdfLook, SdfShape, SequentialAnimation,
    StaggeredAnimation, StatusListener, TickerController, TickerFrame, TimedKeyframeAnimation, TimedKeyframeBuilder,
    TimelineFrame, TweenAnimation,
};
pub use primitives::{
    AnimInstant, Animatable, AnimatableExt, AnyCurve, AnyMotion, Curve, Motion, MotionState, Ramp, Spring, Tween,
    curves, motions,
};
// Widget layer
pub use widgets::AnimatedBuilder;
pub use widgets::{
    Animated, AnimatedPaint, AnimatedSwitcher, AnimationEffect, ContainerTransformFrame, ContainerTransformSpec,
    CopyScope, ElementBounds, ExpandSpec, FadeTransition, Flight, FlightPaint, ImplicitAnimatedBuilder, MorphStyle,
    MorphTransition, PaintPresentation, PresentationClip, RotationTransition, ScaleTransition, SharedContent,
    SharedElement, SharedElementSnapshot, SlideTransition, StageSpans, Ticker, clear_flight, flight,
    last_shared_element, last_shared_element_bounds, set_flight, shared_element_bounds,
};
