//! A headless Aimer app from bytecode, next to the same one compiled by rustc.
use crate::tools::{Fail, INTEL, Package, at_once, command, intel, krate, output, simulator, test};
use aimer_hot_build::Output;
use std::process::Command;

pub fn run(in_simulator: bool) -> Fail {
    println!(
        "== counter, {}",
        if in_simulator { "simulator" } else { "here" }
    );
    let (package, program) = match in_simulator {
        true => (
            Package::prepare(
                test("ios"),
                &["aimer"],
                Some("aarch64-apple-ios-sim"),
            )?,
            "counter",
        ),
        false => (
            Package::prepare(test("counter"), &["aimer"], intel().then_some(INTEL))?,
            "aimer-host",
        ),
    };
    at_once(&["counter_v1", "counter_v2", "counter_v3_layout"], |name| {
        let source = test(&format!("counter/user/{name}.rs"));
        let cache = package.out(&format!("{name}.cache"));
        let to = Output {
            module: package.out(&format!("{name}.abc")),
            cache: Some(cache),
            ..Output::default()
        };
        package
            .compiler
            .compile(&krate("counter", &source), &to)
            .map(drop)
    })?;
    let program = package.build(program)?;
    let mut c = match in_simulator {
        true => {
            let mut c = command("xcrun", &["simctl", "spawn", &simulator()?]);
            c.arg(program);
            c
        }
        false => Command::new(program),
    };
    let text = output(&mut c)?;
    print!("{text}");
    for expected in ["22 of 22 frames identical", "arrivals: as expected"] {
        if !text.contains(expected) {
            return Err(format!("counter: not `{expected}`"));
        }
    }
    Ok(())
}
