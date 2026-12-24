//! Runs Saltty from bytecode, headless or in a real window, and reloads it when its source changes.
use aimer::clipboard::macos_windowing::MacosWindowing;
use aimer::quiver::{
    HeadlessAimerApp, WindowAttr,
    aimer_app::HeadlessOptions,
    winit::{
        dpi::PhysicalSize,
        event::{Ime, WindowEvent},
    },
};
use aimer::*;
use aimer::hot_reload::{self as hot, Host, Outcome, Root, Source, symbols};
use std::time::{Duration, Instant};

const HERE: &str = env!("CARGO_MANIFEST_DIR");
fn module(name: &str) -> String {
    format!("{HERE}/out/{name}.abc")
}
fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(module(name)).unwrap()
}
fn native() -> AnyWidget {
    saltty::widget::SalttyShell::new(25, 100).boxed()
}

type App = HeadlessAimerApp<aimer::modal::ModalHost<Root>>;
fn texts(app: &App) -> Vec<String> {
    app.render_plan()
        .iter()
        .flat_map(|l| {
            l.split("text: \"")
                .skip(1)
                .map(|t| t.split("\", ").next().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect()
}
/// Draws until `done` or ten seconds have passed.
fn until(app: &mut App, what: &str, done: impl Fn(&str) -> bool) {
    let start = Instant::now();
    while !done(&texts(app).join("\n")) {
        if start.elapsed() > Duration::from_secs(10) {
            println!("TIMED OUT waiting for {what}");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
        app.render_frame();
    }
    eprintln!("{what}: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
}
fn shells() -> usize {
    std::thread::sleep(Duration::from_millis(300));
    std::process::Command::new("pgrep")
        .args(["-P", &std::process::id().to_string(), "sh"])
        .output()
        .unwrap()
        .stdout
        .iter()
        .filter(|b| **b == b'\n')
        .count()
}
fn headless(root: Root) {
    let start = Instant::now();
    let mut app: App = AimerApp::start_headless_with(
        root,
        HeadlessOptions {
            size: PhysicalSize::new(890, 508),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    eprintln!("first frame: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
    until(&mut app, "shell prompt", |t| t.contains("ready>"));
    app.send_window_event(WindowEvent::Ime(Ime::Commit(
        "echo answer=$((6*7))\r".into(),
    )));
    until(&mut app, "command output", |t| t.contains("answer=42"));
    let start = Instant::now();
    for _ in 0..50 {
        app.render_frame()
    }
    eprintln!(
        "frame: {:.2} ms",
        start.elapsed().as_secs_f64() * 1e3 / 50.0
    );
    for t in texts(&app) {
        println!("{t}")
    }
    for _ in 0..3 {
        aimer::quiver::rebuild_all_widgets();
        app.pump_frames(120);
    }
    println!("shells after three rebuilds: {}", shells());
}
/// Applies patches named on the command line to a running session, showing the screen after each.
fn reload(patches: impl Iterator<Item = String>) {
    let mut app: App = AimerApp::start_headless_with(
        Root::interpreted(),
        HeadlessOptions {
            size: PhysicalSize::new(890, 508),
            scale_factor: 1.0,
        },
    );
    app.render_frame();
    until(&mut app, "shell prompt", |t| t.contains("ready>"));
    app.send_window_event(WindowEvent::Ime(Ime::Commit("KEEP=alive\r".into())));
    for (n, name) in patches.enumerate() {
        match hot::update(bytes(&name)) {
            Outcome::Patched(s) => println!("{name}: {s}"),
            Outcome::Refused(e) => println!("{name}: refused, {e}"),
            Outcome::Restart(e) => {
                println!("{name}: needs a restart, {e}");
                app.pump_frames(120);
                hot::restart().unwrap();
            }
        }
        app.render_frame();
        until(&mut app, "prompt after patch", |t| t.contains("ready>"));
        app.send_window_event(WindowEvent::Ime(Ime::Commit(format!(
            "echo shell{n}=${{KEEP:-new}}\r"
        ))));
        until(&mut app, "shell answer", |t| {
            t.contains(&format!("shell{n}=alive")) || t.contains(&format!("shell{n}=new"))
        });
        for t in texts(&app) {
            println!("  {t}")
        }
        let mut colors: Vec<String> = app
            .render_plan()
            .iter()
            .flat_map(|l| {
                l.split("Color")
                    .skip(1)
                    .map(|c| c.chars().take(70).collect::<String>())
                    .collect::<Vec<_>>()
            })
            .collect();
        colors.sort();
        colors.dedup();
        println!("  colors: {colors:?}");
        println!("  shells: {}", shells());
    }
}
fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "native" {
        saltty::fonts::register();
        return headless(Root::compiled(native));
    }
    let host = Host::new("saltty", symbols!());
    if mode == "headless" || mode == "reload" {
        eprintln!("load: {}", hot::load(&bytes("saltty")).unwrap());
        hot::call("setup");
        return if mode == "headless" {
            headless(Root::interpreted())
        } else {
            reload(std::env::args().skip(2))
        };
    }
    host.source(Source::from_env())
        .window(
            WindowAttr::new()
                .title("Saltty (bytecode)")
                .inner_size(890, 508)
                .titlebar_drag_height(40.0),
        )
        .native_setup(|| {
            MacosWindowing::new()
                .titlebar_transparent(true)
                .fullscreen_titlebar_transparent(true)
                .title_hidden(true)
                .fullsize_content_view(true)
                .traffic_light_position(14.0, 14.0)
                .titlebar_drag_height(120.0)
                .has_shadow(true)
                .accepts_first_mouse(true)
                .install();
        })
        .run();
}
