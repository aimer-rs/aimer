//! Platform-neutral color values and keyboard-driven color selection.

use core::fmt;

use aimer_widget::base::Color;

use crate::notation::hue_of;

use super::{
    CancelReason, FocusRestorer, FocusTarget, OverlayConsumer, OverlayRequest, PickerOutcome,
    PickerOverlay, PickerSession, PickerSessionError,
};

/// A hue/saturation/value/alpha color, exact enough that every [`Color`] comes back from it as it was.
///
/// Hue is in degrees in `0.0..=360.0`; saturation, value and alpha are percentages in `0.0..=100.0`. The inclusive hue endpoint is
/// retained as a useful boundary even though it is the same hue as zero. A gray has a hue and black a saturation here, which a
/// [`Color`] does not: it is why a picker keeps this and not that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsva {
    hue: f32,
    saturation: f32,
    value: f32,
    alpha: f32,
}

impl Hsva {
    /// Creates a validated HSVA value from whole degrees and percentages.
    pub fn try_new(hue: u16, saturation: u16, value: u16, alpha: u16) -> Result<Self, ColorError> {
        if hue > 360 {
            return Err(ColorError::InvalidHue(hue));
        }
        if saturation > 100 {
            return Err(ColorError::InvalidSaturation(saturation));
        }
        if value > 100 {
            return Err(ColorError::InvalidValue(value));
        }
        if alpha > 100 {
            return Err(ColorError::InvalidAlpha(alpha));
        }
        Ok(Self {
            hue: f32::from(hue),
            saturation: f32::from(saturation),
            value: f32::from(value),
            alpha: f32::from(alpha),
        })
    }

    /// Creates an HSVA value from `color`. A gray has the hue zero, and black the saturation zero.
    pub fn from_color(color: Color) -> Self {
        let (red, green, blue, alpha) = color.to_rgba();
        let (hue, max, min) = hue_of(red, green, blue);
        Self {
            hue,
            saturation: if max == 0.0 { 0.0 } else { (max - min) / max * 100.0 },
            value: max * 100.0,
            alpha: f32::from(alpha) / 255.0 * 100.0,
        }
    }

    /// The HSVA value of `color` that is nearest to this one: where the color has no hue or no saturation of its own, they stay
    /// what they are, and so does everything if it is the color this already is.
    pub fn with_color(self, color: Color) -> Self {
        if self.to_color() == color {
            return self;
        }
        let mut next = Self::from_color(color);
        if next.saturation == 0.0 {
            next.hue = self.hue;
        }
        if next.value == 0.0 {
            next.saturation = self.saturation;
        }
        next
    }

    /// This color with one channel replaced, held inside what the channel can be. What is not a number changes nothing.
    pub fn with_channel(mut self, channel: ColorChannel, value: f32) -> Self {
        if value.is_nan() {
            return self;
        }
        let value = value.clamp(0.0, channel.maximum());
        match channel {
            ColorChannel::Hue => self.hue = value,
            ColorChannel::Saturation => self.saturation = value,
            ColorChannel::Value => self.value = value,
            ColorChannel::Alpha => self.alpha = value,
        }
        self
    }

    /// Returns one channel: degrees for the hue, a percentage for the others.
    #[inline]
    pub const fn channel(self, channel: ColorChannel) -> f32 {
        match channel {
            ColorChannel::Hue => self.hue,
            ColorChannel::Saturation => self.saturation,
            ColorChannel::Value => self.value,
            ColorChannel::Alpha => self.alpha,
        }
    }

    /// Returns the hue in degrees.
    #[inline]
    pub const fn hue(self) -> f32 {
        self.hue
    }

    /// Returns saturation as a percentage.
    #[inline]
    pub const fn saturation(self) -> f32 {
        self.saturation
    }

    /// Returns value/brightness as a percentage.
    #[inline]
    pub const fn value(self) -> f32 {
        self.value
    }

    /// Returns alpha as a percentage.
    #[inline]
    pub const fn alpha(self) -> f32 {
        self.alpha
    }

    /// Converts this HSV value to a [`Color`], each channel rounded to the nearest byte.
    pub fn to_color(self) -> Color {
        let value = self.value / 100.0;
        let chroma = value * self.saturation / 100.0;
        let sector = (self.hue % 360.0) / 60.0;
        let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
        let (red, green, blue) = match sector as u8 {
            0 => (chroma, x, 0.0),
            1 => (x, chroma, 0.0),
            2 => (0.0, chroma, x),
            3 => (0.0, x, chroma),
            4 => (x, 0.0, chroma),
            _ => (chroma, 0.0, x),
        };
        // A hair is added so that a channel that is halfway between two bytes is not rounded down for what a float left out.
        let byte = |channel: f32| (channel * 255.0 + 1e-4).round() as u8;
        let minimum = value - chroma;
        Color::Rgba(byte(red + minimum), byte(green + minimum), byte(blue + minimum), byte(self.alpha / 100.0))
    }
}

impl From<Color> for Hsva {
    fn from(color: Color) -> Self {
        Self::from_color(color)
    }
}

impl From<Hsva> for Color {
    fn from(color: Hsva) -> Self {
        color.to_color()
    }
}

/// The independently keyboard-adjustable color axes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorChannel {
    /// Hue in degrees.
    Hue,
    /// Saturation percentage.
    Saturation,
    /// Value/brightness percentage.
    Value,
    /// Alpha/transparency percentage.
    Alpha,
}

impl ColorChannel {
    /// The most the channel can be: degrees for the hue, a percentage for the others. The least is zero.
    #[inline]
    pub const fn maximum(self) -> f32 {
        match self {
            Self::Hue => 360.0,
            Self::Saturation | Self::Value | Self::Alpha => 100.0,
        }
    }
}

/// Keyboard operations supported by a color axis.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorKey {
    /// Increase by the configured channel step.
    Increase,
    /// Decrease by the configured channel step.
    Decrease,
    /// Move to the channel's minimum.
    Home,
    /// Move to the channel's maximum.
    End,
}

/// Stable identifier for a caller-provided color swatch.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SwatchId(u64);

impl SwatchId {
    /// Creates an application-owned swatch identifier.
    #[inline]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// Returns the application-owned identifier.
    #[inline]
    pub const fn id(self) -> u64 {
        self.0
    }
}

/// A selectable or disabled color swatch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swatch {
    id: SwatchId,
    color: Hsva,
    disabled: bool,
}

impl Swatch {
    /// Creates a swatch with an explicit disabled state.
    pub const fn new(id: SwatchId, color: Hsva, disabled: bool) -> Self {
        Self {
            id,
            color,
            disabled,
        }
    }

    /// Returns the stable swatch identifier.
    #[inline]
    pub const fn id(self) -> SwatchId {
        self.id
    }

    /// Returns the swatch color.
    #[inline]
    pub const fn color(self) -> Hsva {
        self.color
    }

    /// Returns whether the swatch is disabled.
    #[inline]
    pub const fn is_disabled(self) -> bool {
        self.disabled
    }
}

/// Errors returned by color construction and interaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorError {
    /// Hue exceeded 360 degrees.
    InvalidHue(u16),
    /// Saturation exceeded 100 percent.
    InvalidSaturation(u16),
    /// Value exceeded 100 percent.
    InvalidValue(u16),
    /// Alpha exceeded 100 percent.
    InvalidAlpha(u16),
    /// A keyboard step must be non-zero.
    InvalidStep,
    /// Alpha interaction was requested for a picker that does not support it.
    AlphaDisabled,
    /// A swatch was requested but is not registered.
    UnknownSwatch(SwatchId),
    /// A registered swatch cannot be selected.
    DisabledSwatch(SwatchId),
    /// A swatch identifier is already registered.
    DuplicateSwatch(SwatchId),
    /// The picker must be opened before it can be edited.
    Closed,
    /// No overlay host is installed for the presentation request.
    MissingHost,
    /// An installed overlay host cannot represent the presentation request.
    UnsupportedHost,
    /// The overlay policy does not allow this user-driven dismissal reason.
    DismissalNotAllowed(CancelReason),
}

impl fmt::Display for ColorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHue(value) => write!(formatter, "hue {value} is outside 0..=360"),
            Self::InvalidSaturation(value) => {
                write!(formatter, "saturation {value} is outside 0..=100")
            }
            Self::InvalidValue(value) => write!(formatter, "value {value} is outside 0..=100"),
            Self::InvalidAlpha(value) => write!(formatter, "alpha {value} is outside 0..=100"),
            Self::InvalidStep => formatter.write_str("color keyboard steps must be non-zero"),
            Self::AlphaDisabled => formatter.write_str("alpha interaction is disabled"),
            Self::UnknownSwatch(id) => write!(formatter, "swatch {} is not registered", id.id()),
            Self::DisabledSwatch(id) => write!(formatter, "swatch {} is disabled", id.id()),
            Self::DuplicateSwatch(id) => {
                write!(formatter, "swatch {} is already registered", id.id())
            }
            Self::Closed => formatter.write_str("color picker is closed"),
            Self::MissingHost => formatter.write_str("picker overlay host is missing"),
            Self::UnsupportedHost => formatter.write_str("picker overlay host is unsupported"),
            Self::DismissalNotAllowed(reason) => {
                write!(
                    formatter,
                    "picker overlay dismissal is disabled for {reason:?}"
                )
            }
        }
    }
}

impl std::error::Error for ColorError {}

/// A transactional color picker model with keyboard and swatch seams.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPicker {
    session: PickerSession<Hsva>,
    alpha_enabled: bool,
    hue_step: u16,
    channel_step: u8,
    swatches: Vec<Swatch>,
}

impl ColorPicker {
    /// Creates a closed picker with one-degree and one-percent keyboard steps.
    pub fn new(initial: Hsva, alpha_enabled: bool) -> Self {
        Self {
            session: PickerSession::new(initial),
            alpha_enabled,
            hue_step: 1,
            channel_step: 1,
            swatches: Vec::new(),
        }
    }

    /// Opens the picker and resets its draft to the last confirmed color.
    pub fn open(&mut self) {
        self.session.open();
    }

    /// Presents the picker through a checked caller-owned overlay host and
    /// opens its transactional draft.
    pub fn open_with_overlay<C: OverlayConsumer>(
        &mut self,
        consumer: &mut C,
        request: OverlayRequest,
        restore_focus: FocusTarget,
    ) -> Result<PickerOverlay<C::Handle>, ColorError> {
        self.session
            .open_with_overlay(consumer, request, restore_focus)
            .map_err(ColorError::from)
    }

    /// Returns whether the picker is open.
    #[inline]
    pub const fn is_open(&self) -> bool {
        self.session.is_open()
    }

    /// Returns whether the alpha channel accepts keyboard interaction.
    #[inline]
    pub const fn alpha_enabled(&self) -> bool {
        self.alpha_enabled
    }

    /// Returns the last confirmed color.
    #[inline]
    pub const fn value(&self) -> Hsva {
        *self.session.committed()
    }

    /// Returns the current draft color.
    #[inline]
    pub const fn draft(&self) -> Hsva {
        *self.session.draft()
    }

    /// Builds a platform-neutral accessibility snapshot of this picker.
    #[inline]
    pub fn semantics(&self) -> super::ColorPickerSemantics {
        super::ColorPickerSemantics::from_picker(self)
    }

    /// Returns the last confirmed color as a [`Color`].
    #[inline]
    pub fn color(&self) -> Color {
        self.value().to_color()
    }

    /// Sets non-zero hue and channel keyboard increments.
    pub fn set_steps(&mut self, hue_step: u16, channel_step: u8) -> Result<(), ColorError> {
        if hue_step == 0 || channel_step == 0 {
            return Err(ColorError::InvalidStep);
        }
        self.hue_step = hue_step;
        self.channel_step = channel_step;
        Ok(())
    }

    /// Registers a caller-owned swatch, rejecting duplicate identifiers.
    pub fn add_swatch(&mut self, swatch: Swatch) -> Result<(), ColorError> {
        if self
            .swatches
            .iter()
            .any(|existing| existing.id() == swatch.id())
        {
            return Err(ColorError::DuplicateSwatch(swatch.id()));
        }
        self.swatches.push(swatch);
        Ok(())
    }

    /// Returns the registered swatches in insertion order.
    #[inline]
    pub fn swatches(&self) -> &[Swatch] {
        &self.swatches
    }

    /// Selects one enabled swatch into the draft.
    pub fn select_swatch(&mut self, id: SwatchId) -> Result<(), ColorError> {
        if !self.is_open() {
            return Err(ColorError::Closed);
        }
        let Some(swatch) = self.swatches.iter().find(|swatch| swatch.id() == id) else {
            return Err(ColorError::UnknownSwatch(id));
        };
        if swatch.is_disabled() {
            return Err(ColorError::DisabledSwatch(id));
        }
        self.session
            .set_draft(swatch.color())
            .map_err(|_| ColorError::Closed)
    }

    /// Sets one channel on the open draft from a pointer or other continuous
    /// input source.
    pub fn set_channel_value(
        &mut self,
        channel: ColorChannel,
        value: u16,
    ) -> Result<(), ColorError> {
        if !self.is_open() {
            return Err(ColorError::Closed);
        }
        if channel == ColorChannel::Alpha && !self.alpha_enabled {
            return Err(ColorError::AlphaDisabled);
        }
        match channel {
            ColorChannel::Hue if value > 360 => return Err(ColorError::InvalidHue(value)),
            ColorChannel::Saturation if value > 100 => {
                return Err(ColorError::InvalidSaturation(value));
            }
            ColorChannel::Value if value > 100 => return Err(ColorError::InvalidValue(value)),
            ColorChannel::Alpha if value > 100 => return Err(ColorError::InvalidAlpha(value)),
            _ => {}
        }
        let next = self.draft().with_channel(channel, f32::from(value));
        self.session.set_draft(next).map_err(|_| ColorError::Closed)
    }

    /// Applies one keyboard operation to a color channel.
    pub fn handle_key(&mut self, channel: ColorChannel, key: ColorKey) -> Result<(), ColorError> {
        if !self.is_open() {
            return Err(ColorError::Closed);
        }
        if channel == ColorChannel::Alpha && !self.alpha_enabled {
            return Err(ColorError::AlphaDisabled);
        }
        let step = match channel {
            ColorChannel::Hue => f32::from(self.hue_step),
            ColorChannel::Saturation | ColorChannel::Value | ColorChannel::Alpha => {
                f32::from(self.channel_step)
            }
        };
        let current = self.draft();
        let next = match key {
            ColorKey::Increase => current.channel(channel) + step,
            ColorKey::Decrease => current.channel(channel) - step,
            ColorKey::Home => 0.0,
            ColorKey::End => channel.maximum(),
        };
        self.session
            .set_draft(current.with_channel(channel, next))
            .map_err(|_| ColorError::Closed)
    }

    /// Replaces the open draft, as a panel that edits the whole color at once does. A picker that has no alpha keeps the draft
    /// opaque or as see-through as it is.
    pub fn set_draft(&mut self, color: Hsva) -> Result<(), ColorError> {
        let color = if self.alpha_enabled {
            color
        } else {
            color.with_channel(ColorChannel::Alpha, self.draft().alpha())
        };
        self.session.set_draft(color).map_err(|_| ColorError::Closed)
    }

    /// Confirms the current draft.
    pub fn confirm(&mut self) -> Result<PickerOutcome<Hsva>, ColorError> {
        self.session.confirm().map_err(|_| ColorError::Closed)
    }

    /// Cancels the current draft and keeps the last confirmed color.
    pub fn cancel(&mut self, reason: CancelReason) -> Result<PickerOutcome<Hsva>, ColorError> {
        self.session.cancel(reason).map_err(|_| ColorError::Closed)
    }

    /// Confirms the draft, dismisses its overlay, and restores focus.
    pub fn confirm_with_overlay<C: OverlayConsumer, F: FocusRestorer>(
        &mut self,
        overlay: &mut PickerOverlay<C::Handle>,
        consumer: &mut C,
        focus: &mut F,
    ) -> Result<PickerOutcome<Hsva>, ColorError> {
        self.session
            .confirm_with_overlay(overlay, consumer, focus)
            .map_err(ColorError::from)
    }

    /// Cancels the draft according to the overlay policy, dismisses the
    /// overlay, and restores focus.
    pub fn cancel_with_overlay<C: OverlayConsumer, F: FocusRestorer>(
        &mut self,
        overlay: &mut PickerOverlay<C::Handle>,
        reason: CancelReason,
        consumer: &mut C,
        focus: &mut F,
    ) -> Result<PickerOutcome<Hsva>, ColorError> {
        self.session
            .cancel_with_overlay(overlay, reason, consumer, focus)
            .map_err(ColorError::from)
    }

    /// Closes the picker as a programmatic cancellation through its overlay.
    pub fn close_with_overlay<C: OverlayConsumer, F: FocusRestorer>(
        &mut self,
        overlay: &mut PickerOverlay<C::Handle>,
        consumer: &mut C,
        focus: &mut F,
    ) -> Result<PickerOutcome<Hsva>, ColorError> {
        self.cancel_with_overlay(overlay, CancelReason::Programmatic, consumer, focus)
    }
}

impl From<PickerSessionError> for ColorError {
    fn from(error: PickerSessionError) -> Self {
        match error {
            PickerSessionError::Closed => Self::Closed,
            PickerSessionError::MissingHost => Self::MissingHost,
            PickerSessionError::UnsupportedHost => Self::UnsupportedHost,
            PickerSessionError::DismissalNotAllowed(reason) => Self::DismissalNotAllowed(reason),
        }
    }
}
