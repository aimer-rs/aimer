//! Interpreted. Everything imported from `aimer` is compiled.
use aimer::text::{Text, TextButton};
use aimer::*;

#[derive(StatefulWidget)]
#[state(CounterState)]
pub struct Counter {
    start: i32,
}

struct CounterState {
    count: i32,
}

impl State<Counter> for CounterState {
    fn create(widget: Counter) -> Self {
        Self {
            count: widget.start,
        }
    }
    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let updater = this.updater();
        let step = 100;
        Column::new().box_children([
            Text::new(format!("Total is {}!", this.count)).boxed(),
            TextButton::new("Add")
                .on_press(move || updater.set_state(move |s| s.count += step))
                .boxed(),
        ])
    }
}
pub fn root() -> AnyWidget {
    Counter { start: 5 }.boxed()
}
