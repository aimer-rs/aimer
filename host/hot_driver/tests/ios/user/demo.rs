//! Interpreted. Everything imported from `aimer` is compiled.
use aimer::style::{Color, LayoutSpacing, TextStyle};
use aimer::text::{Text, TextButton};
use aimer::*;
use std::{cell::Cell, time::Duration};

#[derive(Debug, Clone)]
enum Entry {
    Tap(u32),
    Tick(u32),
}

#[derive(StatefulWidget)]
#[state(DemoState)]
pub struct Demo {}

struct DemoState {
    taps: u32,
    ticks: u32,
    log: Vec<Entry>,
    started: Cell<bool>,
}

impl State<Demo> for DemoState {
    fn create(_: Demo) -> Self {
        Self {
            taps: 0,
            ticks: 0,
            log: vec![],
            started: Cell::new(false),
        }
    }
    fn build(this: StateView<Self>, _ctx: &BuildContext) -> impl Widget {
        let updater = this.updater();
        if !this.started.replace(true)
            && let Some(venus) = aimer::venus::Venus::current()
        {
            let (updater, mut second) = (this.updater(), venus.interval(Duration::from_secs(1)));
            venus.spawn(async move {
                while second.tick().await.is_ok() {
                    // Nothing to update any more once the widget is gone, for example after a restart.
                    if updater
                        .try_set_state(|s| {
                            s.ticks += 1;
                            if s.ticks % 5 == 0 {
                                s.log.push(Entry::Tick(s.ticks))
                            }
                        })
                        .is_none()
                    {
                        break;
                    }
                }
            });
        }
        eprintln!(
            "[demo] taps {} ticks {} log {:?}",
            this.taps, this.ticks, this.log
        );
        let line = |t: String, size: u32| {
            Text::new(t)
                .text_style(TextStyle::new().font_size(size).color(Color::WHITE))
                .boxed()
        };
        Container::new()
            .color(Color::Rgb(24, 32, 56))
            .padding(LayoutSpacing::all(80))
            .child(
                Column::new().gaps(LayoutSpacing::all(16)).box_children([
                    line(format!("Taps: {}", this.taps), 34),
                    line(format!("Ticks: {}", this.ticks), 34),
                    TextButton::new("Tap me")
                        .style(
                            TextStyle::new()
                                .font_size(24)
                                .color(Color::Rgb(120, 200, 255)),
                        )
                        .on_press(move || {
                            updater.set_state(|s| {
                                s.taps += 1;
                                s.log.push(Entry::Tap(s.taps))
                            })
                        })
                        .boxed(),
                    line(format!("{:?}", this.log), 16),
                ]),
            )
    }
}
pub fn root() -> AnyWidget {
    Demo {}.boxed()
}
