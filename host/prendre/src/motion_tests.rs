use super::*;

const DT: f32 = 1.0 / 60.0;

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Runs the motion at 60 Hz until it stops, returning every position it moved
/// to and how many seconds that took.
fn run(motion: &mut Motion) -> (Vec<(f32, f32)>, f32) {
    let mut path = Vec::new();
    while let Some(at) = motion.step(DT) {
        path.push(at);
        assert!(path.len() < 1200, "it never arrived");
    }
    let seconds = path.len() as f32 * DT;
    (path, seconds)
}

fn placed(at: (f32, f32)) -> Motion {
    let mut motion = Motion::default();
    motion.place(Some(at));
    motion
}

fn gliding(from: (f32, f32), to: (f32, f32), millis: Option<u32>) -> Motion {
    let mut motion = placed(from);
    assert_eq!(
        motion.glide(to, millis),
        None,
        "a glide from a known place is a motion, not a move"
    );
    motion
}

#[test]
fn with_nowhere_to_glide_from_the_pointer_just_arrives() {
    let mut motion = Motion::default();
    assert_eq!(
        motion.glide((100.0, 50.0), None),
        Some((100.0, 50.0)),
        "the caller emits this one move"
    );
    assert!(!motion.is_moving());
    assert_eq!(motion.position(), Some((100.0, 50.0)));
}

#[test]
fn a_pointer_that_is_already_there_does_not_move() {
    let mut motion = placed((5.0, 5.0));
    assert_eq!(motion.glide((5.0, 5.0), Some(500)), None);
    assert!(!motion.is_moving());
    assert_eq!(motion.step(DT), None);
}

#[test]
fn a_glide_arrives_exactly_on_the_target_and_then_stops() {
    let mut motion = gliding((0.0, 0.0), (400.0, 0.0), None);
    assert!(motion.is_moving());
    let (path, _) = run(&mut motion);
    assert_eq!(path.last(), Some(&(400.0, 0.0)), "the last step is the target itself");
    assert!(!motion.is_moving());
    assert_eq!(motion.position(), Some((400.0, 0.0)));
    assert_eq!(motion.step(DT), None, "and nothing more is emitted");
}

#[test]
fn undisturbed_it_stays_near_the_straight_line_and_never_goes_backwards() {
    let mut motion = gliding((0.0, 0.0), (600.0, 300.0), None);
    let (path, _) = run(&mut motion);
    for (x, y) in &path {
        // Distance from the line y = x / 2.
        let off = (y - x / 2.0).abs() / 1.25f32.sqrt();
        assert!(off <= MAX_BOW + 1.0, "({x}, {y}) is {off} px off the line");
    }
    assert!(path.windows(2).all(|w| w[0].0 <= w[1].0), "never backwards");
}

#[test]
fn it_eases_out_of_the_start_and_into_the_end() {
    let mut motion = gliding((0.0, 0.0), (800.0, 0.0), None);
    let (path, _) = run(&mut motion);
    let steps: Vec<f32> = std::iter::once(0.0)
        .chain(path.iter().map(|p| p.0))
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| w[1] - w[0])
        .collect();
    let fastest = steps.iter().cloned().fold(0.0, f32::max);
    assert!(
        steps[0] < fastest / 2.0,
        "slow out of the start: {} vs {fastest}",
        steps[0]
    );
    assert!(*steps.last().unwrap() < fastest / 2.0, "slow into the end");
}

#[test]
fn the_time_follows_the_distance_unless_it_is_asked_for() {
    let time = |d: f32, millis| run(&mut gliding((0.0, 0.0), (d, 0.0), millis)).1;
    let (near, far) = (time(30.0, None), time(2000.0, None));
    assert!(near < far);
    assert!(near >= 0.08, "never a blink: {near}");
    assert!(far <= 1.3, "never a crawl: {far}");
    let asked = time(1000.0, Some(1000));
    assert!((0.7..=1.5).contains(&asked), "about the time asked for: {asked}");
    let quick = time(1000.0, Some(300));
    assert!(quick < asked, "{quick} {asked}");
}

#[test]
fn a_requested_time_is_capped_so_the_client_does_not_give_up_first() {
    let capped = run(&mut gliding((0.0, 0.0), (1000.0, 0.0), Some(u32::MAX))).1;
    assert!(capped <= (MAX_MILLIS as f32 / 1000.0) * 1.6, "{capped}");
}

#[test]
fn a_second_target_mid_flight_is_turned_toward_at_a_limited_rate() {
    let mut motion = gliding((0.0, 0.0), (1200.0, 0.0), Some(900));
    for _ in 0..25 {
        motion.step(DT);
    }
    // A right-angle turn, at speed.
    motion.glide((motion.position().unwrap().0 + 20.0, 600.0), Some(900));
    let mut path = vec![motion.position().unwrap()];
    while let Some(at) = motion.step(DT) {
        path.push(at);
        assert!(path.len() < 600);
    }
    let headings: Vec<f32> = path
        .windows(2)
        .filter(|w| dist(w[0], w[1]) > 1.0)
        .map(|w| (w[1].1 - w[0].1).atan2(w[1].0 - w[0].0))
        .collect();
    let mut turned = 0.0f32;
    for pair in headings.windows(2) {
        let change = (pair[1] - pair[0]).abs();
        assert!(change <= MAX_TURN * DT + 1e-2, "turned {change} rad in one step");
        turned += change;
    }
    assert!(turned > 1.0, "it did turn, through an arc: {turned}");
    assert_eq!(
        path.last().map(|p| (p.0.round(), p.1.round())),
        Some((motion.position().unwrap().0.round(), 600.0))
    );
}

#[test]
fn a_target_behind_it_is_not_a_reversal_on_the_spot() {
    let mut motion = gliding((0.0, 0.0), (1200.0, 0.0), Some(900));
    for _ in 0..25 {
        motion.step(DT);
    }
    let at = motion.position().unwrap();
    motion.glide((at.0 - 300.0, 0.0), Some(900));
    let mut furthest = at.0;
    while let Some(p) = motion.step(DT) {
        furthest = furthest.max(p.0);
    }
    assert!(
        furthest > at.0 + 5.0,
        "it carries on a little before coming round: {furthest} vs {}",
        at.0
    );
    assert_eq!(motion.position(), Some((at.0 - 300.0, 0.0)));
}

#[test]
fn the_velocity_never_jumps_not_even_when_the_target_changes() {
    let mut motion = gliding((0.0, 0.0), (1000.0, 0.0), Some(800));
    let mut last = (0.0, 0.0);
    let mut moved = 0;
    while let Some(_) = motion.step(DT) {
        moved += 1;
        if moved == 20 {
            let at = motion.position().unwrap();
            motion.glide((at.0, 700.0), Some(800));
        }
        let v = motion.velocity();
        let dv = dist(v, last);
        let bound = DECEL.max(ACCEL) * DT + dist(v, (0.0, 0.0)).max(dist(last, (0.0, 0.0))) * MAX_TURN * DT + 1.0;
        assert!(
            dv <= bound,
            "the velocity jumped by {dv} (bound {bound}) at step {moved}"
        );
        last = v;
        assert!(moved < 600);
    }
}

#[test]
fn placing_the_pointer_cancels_any_glide() {
    let mut motion = gliding((0.0, 0.0), (500.0, 0.0), None);
    motion.step(DT);
    motion.place(Some((10.0, 10.0)));
    assert!(!motion.is_moving());
    assert_eq!(motion.position(), Some((10.0, 10.0)));
    motion.place(None);
    assert_eq!(motion.position(), None);
}

#[test]
fn the_braking_curve_never_asks_for_more_than_the_pointer_can_do() {
    // Between two close distances the speed may fall by no more than DECEL allows.
    let mut d = 0.5;
    while d < 3000.0 {
        let next = d * 1.01;
        let (fast, slow) = (brake_speed(next), brake_speed(d));
        // Falling from `fast` to `slow` over the gap takes (next-d)/mean-speed seconds.
        let seconds = (next - d) / ((fast + slow) / 2.0);
        assert!(
            (fast - slow) / seconds <= DECEL * 1.02,
            "at {d}: {} px/s²",
            (fast - slow) / seconds
        );
        d = next;
    }
    assert!(
        brake_speed(0.0) == 0.0 && brake_speed(0.4) < 10.0,
        "it settles into the target"
    );
}

/// The speed at every step of a glide, in pixels a second.
fn speeds(motion: &mut Motion) -> Vec<f32> {
    let mut last = motion.position().expect("placed");
    let mut out = Vec::new();
    while let Some(at) = motion.step(DT) {
        out.push(dist(last, at) / DT);
        last = at;
        assert!(out.len() < 1200, "it never arrived");
    }
    out
}

/// The middle half of a glide, where it is cruising and neither starting nor braking.
fn cruise_of(speeds: &[f32]) -> &[f32] {
    &speeds[speeds.len() / 4..speeds.len() * 3 / 4]
}

#[test]
fn a_hand_does_not_hold_one_speed_while_it_cruises() {
    let mut motion = gliding((0.0, 0.0), (1600.0, 0.0), Some(1200));
    let all = speeds(&mut motion);
    let cruise = cruise_of(&all);
    let (low, high) = cruise
        .iter()
        .fold((f32::MAX, 0.0f32), |(l, h), &s| (l.min(s), h.max(s)));
    let mean = cruise.iter().sum::<f32>() / cruise.len() as f32;
    assert!((high - low) / mean > 0.1, "cruise speed is flat: {low}..{high}");
    assert!(
        low > mean * 0.6 && high < mean * 1.4,
        "uneven, not erratic: {low}..{high} around {mean}"
    );
}

#[test]
fn the_speed_changes_gradually_not_in_jerks() {
    let mut motion = gliding((0.0, 0.0), (1600.0, 0.0), Some(1200));
    let all = speeds(&mut motion);
    let cruise = cruise_of(&all);
    for pair in cruise.windows(2) {
        let accel = (pair[1] - pair[0]).abs() / DT;
        assert!(accel <= ACCEL, "speed changed at {accel} px/s²");
    }
}

#[test]
fn every_glide_has_its_own_pace_but_the_same_run_repeats_exactly() {
    let path_of = |motion: &mut Motion| run(motion).0;
    // The same history gives the same paths: nothing here is left to chance.
    let (mut a, mut b) = (
        gliding((0.0, 0.0), (900.0, 0.0), None),
        gliding((0.0, 0.0), (900.0, 0.0), None),
    );
    let (first, again) = (path_of(&mut a), path_of(&mut b));
    assert_eq!(first, again, "repeatable");
    // The next glide over the same ground is not a copy of the last.
    a.place(Some((0.0, 0.0)));
    a.glide((900.0, 0.0), None);
    assert_ne!(first, path_of(&mut a), "a hand never repeats itself");
}

#[test]
fn the_wobble_does_not_change_how_long_a_glide_takes_by_much() {
    for glide in 0..12 {
        let mut motion = placed((0.0, 0.0));
        for _ in 0..glide {
            // Burn through glides so each run draws a different pace.
            motion.glide((10.0, 0.0), None);
            motion.place(Some((0.0, 0.0)));
        }
        motion.glide((1000.0, 0.0), Some(1000));
        let seconds = run(&mut motion).1;
        assert!((0.75..=1.45).contains(&seconds), "glide {glide} took {seconds}s");
        assert_eq!(
            motion.position(),
            Some((1000.0, 0.0)),
            "and it still lands on the target"
        );
    }
}

/// The furthest the path strays from the x axis, signed, over a glide along it.
fn bow_of(motion: &mut Motion) -> f32 {
    run(motion)
        .0
        .iter()
        .map(|p| p.1)
        .fold(0.0, |far: f32, y| if y.abs() > far.abs() { y } else { far })
}

#[test]
fn a_hand_bows_a_little_on_the_way_and_comes_back_to_the_target() {
    let mut motion = gliding((0.0, 0.0), (1000.0, 0.0), None);
    let (path, _) = run(&mut motion);
    let far = path.iter().map(|p| p.1.abs()).fold(0.0, f32::max);
    assert!(
        (6.0..=MAX_BOW + 1.0).contains(&far),
        "a slight curve, not a line and not a swerve: {far}"
    );
    assert_eq!(path.last(), Some(&(1000.0, 0.0)), "it still lands on the target");
    let start = path[..path.len() / 8].iter().map(|p| p.1.abs()).fold(0.0, f32::max);
    assert!(
        start < far * 0.6,
        "it leaves along the line and bends later: {start} vs {far}"
    );
    let end = path[path.len() * 7 / 8..].iter().map(|p| p.1.abs()).fold(0.0, f32::max);
    assert!(end < far * 0.6, "and comes back onto it: {end} vs {far}");
}

#[test]
fn the_curve_bends_one_way_and_does_not_wiggle() {
    let mut motion = gliding((0.0, 0.0), (1000.0, 0.0), None);
    let (path, _) = run(&mut motion);
    let side = path
        .iter()
        .map(|p| p.1)
        .fold(0.0, |far: f32, y| if y.abs() > far.abs() { y } else { far })
        .signum();
    assert!(
        path.iter().all(|p| p.1 * side >= -0.5),
        "it never crosses to the other side of the line"
    );
}

#[test]
fn glides_bow_to_either_side_by_different_amounts() {
    let mut motion = placed((0.0, 0.0));
    let mut bows = Vec::new();
    for _ in 0..16 {
        motion.place(Some((0.0, 0.0)));
        motion.glide((1000.0, 0.0), None);
        bows.push(bow_of(&mut motion));
    }
    assert!(
        bows.iter().any(|b| *b > 3.0) && bows.iter().any(|b| *b < -3.0),
        "both sides: {bows:?}"
    );
    assert!(bows.iter().all(|b| b.abs() <= MAX_BOW + 1.0), "{bows:?}");
    let first = bows[0];
    assert!(
        bows.iter().any(|b| (b - first).abs() > 2.0),
        "not all the same size: {bows:?}"
    );
}

#[test]
fn a_short_hop_stays_straight() {
    let mut motion = gliding((0.0, 0.0), (24.0, 0.0), None);
    assert!(bow_of(&mut motion).abs() < 1.0);
}
