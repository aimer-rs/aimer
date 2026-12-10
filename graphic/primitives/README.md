# aimer_primitives

Small value types shared by every layer of the Cupid renderer: [`Rect`], [`Vec2d`],
[`Rgba8`], [`Mat3`], texture ids and the identity hasher.

Corner radii are plain `f32`s whose sign is the style: negative means a
continuous (Apple style) corner. [`clamp_radius`], [`clamp_radius_to_box`] and
[`inset_radius`] change the size of a radius without losing it.

The crate has no GPU, font or scene dependencies so that the scene model and each
render pipeline can depend on it without depending on each other.
