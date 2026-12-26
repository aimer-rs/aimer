//! Runs an Aimer app whose widgets exist only as bytecode, then replaces its code live.
#![allow(static_mut_refs)]
use aimer::quiver::winit::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{DeviceId, ElementState, MouseButton, WindowEvent},
};
use aimer::*;
use aimer::hot_reload::{self as hot, Host, Root, symbols};
use std::time::Instant;
/// The same app compiled by rustc, to compare against.
#[path = "../user/counter_v1.rs"]
mod counter;

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new(env!("AIMER_SYMBOLS")).join(format!("{name}.abc"))).unwrap()
}
fn load(name: &str) -> String {
    match hot::load(&bytes(name)) {
        Ok(report) => format!("{name}: {report}"),
        Err(e) => format!("{name}: refused, {e}"),
    }
}
fn refresh<W: Widget>(app: &mut App<W>) {
    aimer::quiver::rebuild_all_widgets();
    app.pump_frames(120);
}

type App<W> = aimer::quiver::HeadlessAimerApp<W>;

/// Clicks the centre of the text `label`, then draws until the app is idle.
fn click<W: Widget>(app: &mut App<W>, label: &str) {
    let line = app
        .render_plan()
        .into_iter()
        .find(|l| l.contains(&format!("text: \"{label}\"")))
        .expect("label on screen");
    let number = |key: &str| {
        line.split_once(key)
            .unwrap()
            .1
            .split([',', ' ', '}'])
            .next()
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    let position = PhysicalPosition::new(
        number("x: ") + number("width: ") / 2.0,
        number(" y: ") + number("height: ") / 2.0,
    );
    let device_id = DeviceId::dummy();
    app.send_window_event(WindowEvent::CursorMoved {
        device_id,
        position,
    });
    for state in [ElementState::Pressed, ElementState::Released] {
        app.send_window_event(WindowEvent::MouseInput {
            device_id,
            state,
            button: MouseButton::Left,
        })
    }
    app.pump_frames(120);
}
fn texts<W: Widget>(app: &App<W>) -> Vec<String> {
    app.render_plan()
        .iter()
        .flat_map(|l| {
            l.split("text: \"")
                .skip(1)
                .map(|t| t.split('"').next().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect()
}
/// Rebuilds every widget, as resizing a window does.
fn rebuild<W: Widget>(app: &mut App<W>, width: u32) {
    app.send_window_event(WindowEvent::Resized(PhysicalSize::new(width, 800)));
    app.pump_frames(120);
}

/// The part of the session both versions run. Returns every drawn frame and the time per click.
fn session<W: Widget>(app: &mut App<W>) -> (Vec<Vec<String>>, f64) {
    let mut frames = vec![];
    app.render_frame();
    frames.push(app.render_plan());
    let start = Instant::now();
    for _ in 0..20 {
        click(app, "Add");
        frames.push(app.render_plan())
    }
    let time = start.elapsed().as_secs_f64() * 1e3 / 20.0;
    rebuild(app, 900);
    frames.push(app.render_plan());
    (frames, time)
}
fn main() {
    Host::new("counter", symbols!());
    println!("{}", load("counter_v1"));
    let native = {
        let mut app = AimerApp::start_headless(Root::compiled(counter::root));
        session(&mut app)
    };
    let mut app = AimerApp::start_headless(Root::interpreted());
    let ours = session(&mut app);
    println!(
        "{} of {} frames identical to native; click to idle: {:.2} ms (native {:.2} ms)",
        ours.0.iter().zip(&native.0).filter(|(a, b)| a == b).count(),
        native.0.len(),
        ours.1,
        native.1
    );
    println!("  before patch: {:?}", texts(&app));
    println!("{}", load("counter_v2"));
    refresh(&mut app);
    println!("  after patch:  {:?}", texts(&app));
    click(&mut app, "Add");
    println!("  after click:  {:?}", texts(&app));
    println!("{}", load("counter_v1"));
    click(&mut app, "Add");
    println!("  old button, new text: {:?}", texts(&app));
    println!("{}", load("counter_v3_layout"));
    refresh(&mut app);
    println!("  still alive:  {:?}", texts(&app));
    drop(app);
    vm::vm().restart();
    println!("{}", load("counter_v3_layout"));
    let mut app = AimerApp::start_headless(Root::interpreted());
    app.render_frame();
    println!("  after reset:  {:?}", texts(&app));
    drop(app);
    arrivals()
}
/// Draws and waits until `text` is on the screen, for at most five seconds.
fn until<W: Widget>(app: &mut App<W>, text: &str) -> bool {
    let start = Instant::now();
    while !texts(app).iter().any(|t| t == text) {
        if start.elapsed().as_secs() >= 5 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.pump_frames(120);
    }
    true
}
/// What a running app does with bytecode that arrives by itself, good and bad.
fn arrivals() {
    vm::vm().restart();
    load("counter_v1");
    let mut app = AimerApp::start_headless(Root::interpreted().live());
    app.pump_frames(120);
    click(&mut app, "Add");
    let good = bytes("counter_v2");
    let mut other_format = good.clone();
    other_format[8] ^= 1;
    // The name of the libraries follows five numbers and its length.
    let mut other_libraries = good.clone();
    other_libraries[50] ^= 1;
    for (what, bad) in [
        ("another format", other_format),
        ("other libraries", other_libraries),
        ("half a file", good[..good.len() / 2].to_vec()),
        ("no bytecode", b"hello".to_vec()),
    ] {
        match hot::update(bad.clone()) {
            hot::Outcome::Refused(why) => println!("  {what}: refused, {why}"),
            other => panic!("{what} was not refused: {other:?}"),
        }
        hot::submit(bad, "");
        std::thread::sleep(std::time::Duration::from_millis(120));
        app.pump_frames(120);
        assert!(until(&mut app, "Count: 6"), "the app stopped after {what}")
    }
    hot::submit(good, "");
    assert!(until(&mut app, "Total is 6!"), "good bytecode after bad");
    // A second save while the app is blank for a restart. The newest must win, and the app must come back.
    hot::submit(bytes("counter_v3_layout"), "");
    let start = Instant::now();
    while !hot::is_waiting() && start.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.pump_frames(120);
    }
    hot::submit(bytes("counter_v2"), "");
    assert!(
        until(&mut app, "Total is 5!"),
        "saved again during a restart"
    );
    println!("  arrivals: as expected");
}
