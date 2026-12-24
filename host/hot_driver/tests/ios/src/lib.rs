//! An iOS app that gets its user interface as bytecode from the Mac: when it starts, and on every edit.
use aimer::AimerApp;
use aimer::hot_reload::{Host, Root, Source, symbols};
use std::time::Duration;

/// The same app compiled by rustc, to compare against.
#[path = "../user/demo.rs"]
mod demo;

/// Clicks where the Mac asks, the way the Swift launcher reports a mouse or trackpad.
fn click(x: f64, y: f64) {
    unsafe extern "C" {
        fn aimer_ios_pointer_event(kind: u32, x: f64, y: f64, button: u32, flags: u64);
    }
    for kind in [0, 2, 3] {
        unsafe { aimer_ios_pointer_event(kind, x, y, 0, 0) }
        std::thread::sleep(Duration::from_millis(30))
    }
}
/// Called by the Swift launcher.
#[unsafe(no_mangle)]
pub extern "C" fn __generated_entrance_point() {
    if std::env::var_os("NATIVE").is_some() {
        return AimerApp::start(Root::compiled(demo::root));
    }
    Host::new("demo", symbols!())
        .source(Source::from_env().on_click(click))
        .run()
}
