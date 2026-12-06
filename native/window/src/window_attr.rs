use winit::dpi::LogicalSize;
use winit::window::WindowAttributes;

/// Describes a native window: the one an `AimerApp` starts with, or one opened
/// later with [`NewWindow`](crate::NewWindow) or the [`Window`](crate::Window)
/// widget.
///
/// `WindowAttr` is deliberately independent of `winit`, so applications can
/// configure the window without coupling their public API to the windowing
/// backend. Build one with [`Self::new`], apply the desired properties, and
/// pass it to `AimerApp::window`, or to the window that is being opened.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowAttr {
    pub(crate) title: String,
    pub(crate) inner_size: (u32, u32),
    pub(crate) min_inner_size: Option<(u32, u32)>,
    pub(crate) max_inner_size: Option<(u32, u32)>,
    pub(crate) resizable: bool,
    pub(crate) decorations: bool,
    pub(crate) transparent: bool,
    pub(crate) visible: bool,
    pub(crate) maximized: bool,
    pub(crate) extend_into_titlebar: bool,
    pub(crate) titlebar_drag_height: Option<f32>,
    pub(crate) remember: Option<String>,
}

impl WindowAttr {
    /// Creates window attributes with Aimer's standard desktop appearance.
    #[inline]
    pub fn new() -> Self {
        Self {
            title: "Aimer".to_owned(),
            inner_size: (1150, 800),
            min_inner_size: None,
            max_inner_size: None,
            resizable: true,
            decorations: true,
            transparent: false,
            visible: true,
            maximized: false,
            extend_into_titlebar: false,
            titlebar_drag_height: None,
            remember: None,
        }
    }

    /// Sets the text shown in the native window's title bar.
    #[inline]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets the initial logical width and height of the window.
    #[inline]
    pub fn inner_size(mut self, width: u32, height: u32) -> Self {
        self.inner_size = (width, height);
        self
    }

    /// Sets the smallest logical width and height the window may have.
    #[inline]
    pub fn min_inner_size(mut self, width: u32, height: u32) -> Self {
        self.min_inner_size = Some((width, height));
        self
    }

    /// Sets the largest logical width and height the window may have.
    #[inline]
    pub fn max_inner_size(mut self, width: u32, height: u32) -> Self {
        self.max_inner_size = Some((width, height));
        self
    }

    /// Controls whether the user can resize the window.
    #[inline]
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Controls whether the platform window decorations are shown.
    #[inline]
    pub fn decorations(mut self, decorations: bool) -> Self {
        self.decorations = decorations;
        self
    }

    /// Controls whether the native window has a transparent background.
    #[inline]
    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// Controls whether the window is visible when it is created.
    #[inline]
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Controls whether the window starts maximized.
    #[inline]
    pub fn maximized(mut self, maximized: bool) -> Self {
        self.maximized = maximized;
        self
    }

    /// Extends the window's client drawing surface into the native titlebar area
    /// while preserving native window borders, shadows, and snapping where supported.
    ///
    /// On Windows, this keeps the DWM frame (rounded corners, drop shadow, resize
    /// borders, Aero Snap) while letting widgets draw all the way to the top edge.
    /// Pair with [`Self::titlebar_drag_height`] so unclaimed clicks in the top strip
    /// drag the window or double-click to maximize.
    #[inline]
    pub fn extend_into_titlebar(mut self, extend: bool) -> Self {
        self.extend_into_titlebar = extend;
        self
    }

    /// Sets the height, in logical pixels from the top edge, of the titlebar strip
    /// where an unclaimed primary press drags the window (and a double-click toggles
    /// maximize). Non-positive or non-finite values disable the drag strip.
    #[inline]
    pub fn titlebar_drag_height(mut self, height: f32) -> Self {
        self.titlebar_drag_height = (height.is_finite() && height > 0.0).then_some(height);
        self
    }

    /// Whether the client surface is extended into the native titlebar area.
    #[inline]
    pub fn is_extended_into_titlebar(&self) -> bool {
        self.extend_into_titlebar
    }

    /// The configured height of the draggable titlebar strip in logical pixels, if any.
    #[inline]
    pub fn titlebar_drag_height_value(&self) -> Option<f32> {
        self.titlebar_drag_height
    }

    /// Makes the window remember where it was, how big, and whether it was
    /// maximized or full screen, under `name`.
    ///
    /// The state is saved when the window closes and when the application
    /// ends, and restored the next time a window with the same name opens,
    /// even in a later run. It takes the place of [`inner_size`](Self::inner_size)
    /// and [`maximized`](Self::maximized), which stay the defaults for the
    /// first run. A remembered position that is no longer on any screen, such
    /// as one on a monitor that was unplugged, is ignored.
    ///
    /// Windows that share a name share the state; the last one to close wins.
    /// A name should be short and stable, such as `"main"`.
    #[inline]
    pub fn remember(mut self, name: impl Into<String>) -> Self {
        self.remember = Some(name.into());
        self
    }

    /// The name the window's state is remembered under, if it is.
    #[inline]
    pub fn remembered_as(&self) -> Option<&str> {
        self.remember.as_deref()
    }

    /// Whether the user can resize the window.
    #[inline]
    pub fn is_resizable(&self) -> bool {
        self.resizable
    }

    /// Whether the window is visible when it is created.
    #[inline]
    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// The attributes in the form the platform loop creates a window from.
    #[doc(hidden)]
    pub fn to_winit(&self) -> WindowAttributes {
        let mut attributes = WindowAttributes::default()
            .with_inner_size(LogicalSize::new(self.inner_size.0, self.inner_size.1))
            .with_title(self.title.clone())
            .with_resizable(self.resizable)
            .with_decorations(self.decorations)
            .with_transparent(self.transparent)
            .with_visible(self.visible)
            .with_maximized(self.maximized);

        if let Some((width, height)) = self.min_inner_size {
            attributes = attributes.with_min_inner_size(LogicalSize::new(width, height));
        }
        if let Some((width, height)) = self.max_inner_size {
            attributes = attributes.with_max_inner_size(LogicalSize::new(width, height));
        }

        attributes
    }
}

impl Default for WindowAttr {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::WindowAttr;

    #[test]
    fn window_attributes_have_aimer_defaults() {
        let attributes = WindowAttr::new();

        assert_eq!(attributes.title, "Aimer");
        assert_eq!(attributes.inner_size, (1150, 800));
        assert_eq!(attributes.min_inner_size, None);
        assert_eq!(attributes.max_inner_size, None);
        assert!(attributes.resizable);
        assert!(attributes.decorations);
        assert!(!attributes.transparent);
        assert!(attributes.visible);
        assert!(!attributes.maximized);
        assert!(!attributes.is_extended_into_titlebar());
        assert_eq!(attributes.titlebar_drag_height_value(), None);
        assert_eq!(attributes.remembered_as(), None);
    }

    #[test]
    fn titlebar_extension_and_drag_height_sanitize_invalid_values() {
        let extended = WindowAttr::new()
            .extend_into_titlebar(true)
            .titlebar_drag_height(40.0);
        assert!(extended.is_extended_into_titlebar());
        assert_eq!(extended.titlebar_drag_height_value(), Some(40.0));

        for invalid in [0.0, -10.0, f32::NAN, f32::INFINITY] {
            let cleared = extended.clone().titlebar_drag_height(invalid);
            assert_eq!(cleared.titlebar_drag_height_value(), None);
        }
    }

    #[test]
    fn a_window_can_be_remembered_by_name() {
        let attributes = WindowAttr::new().remember("main");

        assert_eq!(attributes.remembered_as(), Some("main"));
        assert!(attributes.is_resizable());
    }

    #[test]
    fn window_attributes_can_be_configured_with_aimer_methods() {
        let attributes = WindowAttr::new()
            .title("Configured Window")
            .inner_size(900, 600)
            .min_inner_size(480, 320)
            .max_inner_size(1920, 1080)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .visible(false)
            .maximized(true);

        assert_eq!(attributes.title, "Configured Window");
        assert_eq!(attributes.inner_size, (900, 600));
        assert_eq!(attributes.min_inner_size, Some((480, 320)));
        assert_eq!(attributes.max_inner_size, Some((1920, 1080)));
        assert!(!attributes.resizable);
        assert!(!attributes.decorations);
        assert!(attributes.transparent);
        assert!(!attributes.visible);
        assert!(attributes.maximized);
    }
}
