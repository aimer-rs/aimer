use crate::{app, pass::Pass, reload};
use aimer_container::ZeroSizedBox;
use aimer_venus::Venus;
use aimer_widget::base::BuildContext;
use aimer_widget::{
    AnyElement, AnyWidget, CreatedAt, Element, State, StateUpdater, StateView, StatefulElement, Widget,
};
use std::cell::{Cell, RefCell};
use std::time::Duration;

/// How long new code may wait before the UI thread looks for it.
const LOOK: Duration = Duration::from_millis(50);

/// The compiled widget above the interpreted app. It builds again only to clear the app for a restart, or
/// when the app's `main` changed; other new code
/// rebuilds the app's own widgets, which keep their state.
pub struct Root {
    make: fn() -> AnyWidget,
    live: bool,
    created_at: CreatedAt,
}
impl Root {
    /// Shows the app that was loaded.
    #[track_caller]
    pub fn interpreted() -> Root {
        Root::compiled(app::root)
    }
    /// Shows a compiled app in the same place, to compare an interpreted one with.
    #[track_caller]
    pub fn compiled(make: fn() -> AnyWidget) -> Root {
        Root {
            make,
            live: false,
            created_at: CreatedAt::here(),
        }
    }
    /// Makes the running app take what [`submit`](crate::submit) hands over.
    pub fn live(mut self) -> Root {
        self.live = true;
        self
    }
}
impl Widget for Root {
    fn to_element(self, ctx: &BuildContext) -> AnyElement {
        let created_at = self.created_at;
        StatefulElement::new_with_name::<Self, RootState>(self, ctx, "HotReloadRoot", None)
            .0
            .boxed()
            .created_at(created_at)
    }
}
struct RootState {
    make: fn() -> AnyWidget,
    live: Cell<bool>,
    blank: bool,
}
aimer_tls::thread_local! {
    static UPDATE: RefCell<Option<StateUpdater<RootState>>> = const { RefCell::new(None) };
    static BLANK: Cell<bool> = const { Cell::new(true) };
}
impl State<Root> for RootState {
    fn create(widget: Root) -> Self {
        Self {
            make: widget.make,
            live: Cell::new(widget.live),
            blank: reload::is_waiting(),
        }
    }
    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        UPDATE.set(Some(this.updater()));
        if this.live.get()
            && let Some(venus) = Venus::current()
        {
            this.live.set(false);
            aimer_quiver::frame_panic::on_frame_panic(Some(reload::drawing_panicked));
            let mut ticker = venus.interval(LOOK);
            venus.spawn(async move {
                while ticker.tick().await.is_ok() {
                    reload::tick()
                }
            });
        }
        BLANK.set(this.blank);
        // While blank, the old tree is gone, so a restart cannot mix old values with new code.
        Pass(if this.blank {
            Widget::boxed(ZeroSizedBox)
        } else {
            (this.make)()
        })
    }
}
/// Whether no widget of the app is in the tree. Asking to clear it takes effect with the next frame.
pub(crate) fn is_blank() -> bool {
    BLANK.get()
}
/// Makes the root build again and take the app's new first widget.
pub(crate) fn remake() {
    UPDATE.with_borrow(|u| {
        if let Some(u) = u {
            u.set_state(|_| {})
        }
    })
}
pub(crate) fn set_blank(blank: bool) {
    UPDATE.with_borrow(|u| {
        if let Some(u) = u {
            u.set_state(move |s| s.blank = blank)
        }
    })
}
