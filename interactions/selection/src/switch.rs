use aimer_widget::CreatedAt;
use std::rc::Rc;

use aimer_widget::base::BuildContext;
use aimer_widget::{AnyElement, State, StateView, StateUpdater, StatefulElement, Widget};

use crate::binary::{Binary, ChangeCallback, VisualBuilder};
use crate::common::{Common, common_setters};
use crate::indicator::Mark;
use crate::semantics::{SelectionSemantics, SemanticRole};
use crate::visual::ToggleVisualState;

/// A controlled on/off switch.
///
/// A switch never changes its own value: a tap or an activation key calls
/// [`on_change`](Self::on_change) with the opposite value, and the owner
/// rebuilds the switch with [`value`](Self::value).
///
/// # Examples
///
/// ```
/// use aimer_selection::Switch;
///
/// let switch = Switch::new()
///     .value(false)
///     .label("Notifications")
///     .on_change(|on| assert!(on));
/// ```
pub struct Switch {
    value: bool,
    common: Common,
    on_change: Option<ChangeCallback<bool>>,
    builder: Option<VisualBuilder<bool>>,
    /// Where this widget was created, for an inspector.
    created_at: CreatedAt,
}

impl Default for Switch {
    #[inline]
    #[track_caller]
    fn default() -> Self {
        Self::new()
    }
}

impl Switch {
    /// Creates an off switch with no callback or label.
    #[inline]
    #[track_caller]
    pub fn new() -> Self {
        Self {
            created_at: CreatedAt::here(),
            value: false,
            common: Common::default(),
            on_change: None,
            builder: None,
        }
    }

    /// Sets the caller-owned value.
    #[inline]
    pub fn value(mut self, value: bool) -> Self {
        self.value = value;
        self
    }

    /// Registers the callback that receives proposed values.
    #[inline]
    pub fn on_change<F>(mut self, callback: F) -> Self
    where
        F: Fn(bool) + 'static,
    {
        self.on_change = Some(Rc::new(callback));
        self
    }

    common_setters!();

    /// Replaces the default track and label with a composition of your own.
    ///
    /// The closure runs on every rebuild and receives the value, label, and
    /// interaction flags. Pointer, keyboard, focus, disabled, and callback
    /// behavior stay with the switch.
    ///
    /// # Examples
    ///
    /// ```
    /// use aimer_selection::Switch;
    /// use aimer_text::Text;
    ///
    /// let switch = Switch::new().builder(|state| Text::new(if state.is_on() { "On" } else { "Off" }));
    /// ```
    #[inline]
    pub fn builder<F, W>(mut self, builder: F) -> Self
    where
        F: for<'a> Fn(ToggleVisualState<'a>) -> W + 'static,
        W: Widget + 'static,
    {
        self.builder = Some(Rc::new(move |state| builder(state).boxed()));
        self
    }

    /// Returns a snapshot of the switch for assistive technology.
    pub fn semantics(&self) -> SelectionSemantics {
        SelectionSemantics::new(SemanticRole::Switch, &self.common).checked(self.value.into())
    }
}

type SwitchState = Binary<bool, bool>;

impl State<Switch> for SwitchState {
    fn create(widget: Switch) -> Self {
        Binary::new(
            widget.value,
            Mark::Switch { on: widget.value },
            Some(!widget.value),
            widget.on_change,
            widget.common,
            widget.builder,
        )
    }

    fn on_mount(&mut self, updater: StateUpdater<Self>) {
        self.init(updater);
    }

    fn adopt_config_from(&mut self, new: Self) {
        self.adopt(new);
    }

    fn build(this: StateView<Self>, ctx: &BuildContext) -> impl Widget {
        this.render(ctx)
    }
}

impl Widget for Switch {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, SwitchState>(self, ctx, "Switch", None)
            .0
            .boxed()
            .created_at(created_at)
    }

    fn name(&self) -> &'static str {
        "Switch"
    }
}

