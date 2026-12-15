use std::time::Duration;

use aimer_time::Instant;

use super::*;

const SHIFT: ChordMods = ChordMods::SHIFT;
const CTRL: ChordMods = ChordMods::CTRL;
const NONE: ChordMods = ChordMods::NONE;

fn ms(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

#[test]
fn two_quick_taps_of_one_modifier_are_a_double_tap() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    assert_eq!(tap.modifiers_changed(SHIFT, ms(t0, 0)), None);
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 60)), None);
    assert_eq!(tap.modifiers_changed(SHIFT, ms(t0, 150)), None);
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 210)), Some(SHIFT));
}

#[test]
fn a_double_tap_is_spent_so_a_third_tap_starts_over() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    for (at, held) in [(0, SHIFT), (50, NONE), (100, SHIFT)] {
        tap.modifiers_changed(held, ms(t0, at));
    }
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 150)), Some(SHIFT));
    tap.modifiers_changed(SHIFT, ms(t0, 200));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 250)), None);
}

#[test]
fn taps_that_are_too_far_apart_are_not_a_double_tap() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.modifiers_changed(NONE, ms(t0, 50));
    tap.modifiers_changed(SHIFT, ms(t0, 900));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 950)), None);
    // The late tap is the first of a new pair.
    tap.modifiers_changed(SHIFT, ms(t0, 1000));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 1050)), Some(SHIFT));
}

#[test]
fn a_modifier_that_is_held_is_not_a_tap() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    // Held for a shift-click, say, and then tapped: the long hold is no tap.
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.modifiers_changed(NONE, ms(t0, 2000));
    tap.modifiers_changed(SHIFT, ms(t0, 2050));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 2100)), None);
}

#[test]
fn a_key_between_the_taps_cancels_them() {
    // Typing a capital letter holds shift and releases it; two of them in a row are not a double tap.
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.interrupt();
    tap.modifiers_changed(NONE, ms(t0, 50));
    tap.modifiers_changed(SHIFT, ms(t0, 100));
    tap.interrupt();
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 150)), None);
}

#[test]
fn a_key_between_two_clean_taps_cancels_the_first() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.modifiers_changed(NONE, ms(t0, 50));
    tap.interrupt();
    tap.modifiers_changed(SHIFT, ms(t0, 100));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 150)), None);
}

#[test]
fn another_modifier_joining_cancels_the_tap() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.modifiers_changed(SHIFT | CTRL, ms(t0, 20));
    tap.modifiers_changed(NONE, ms(t0, 60));
    tap.modifiers_changed(SHIFT, ms(t0, 100));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 150)), None);
}

#[test]
fn different_modifiers_do_not_pair_up() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.modifiers_changed(NONE, ms(t0, 50));
    tap.modifiers_changed(CTRL, ms(t0, 100));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 150)), None);
}

#[test]
fn reset_forgets_a_tap_that_is_half_done() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.modifiers_changed(SHIFT, ms(t0, 0));
    tap.modifiers_changed(NONE, ms(t0, 50));
    tap.interrupt();
    tap.modifiers_changed(SHIFT, ms(t0, 100));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 120)), None);
}

#[test]
fn a_release_with_no_press_seen_is_ignored() {
    // The window may have been given focus with the key already down.
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 0)), None);
    tap.modifiers_changed(SHIFT, ms(t0, 100));
    assert_eq!(tap.modifiers_changed(NONE, ms(t0, 150)), None);
}

const META: ChordMods = ChordMods::META;

fn tapped(modifier: ChordMods, held: ChordMods) -> Option<Tapped> {
    Some(Tapped { modifier, held })
}

#[test]
fn a_modifier_tapped_twice_while_another_is_held_is_a_double_tap_with_it_held() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    assert_eq!(tap.observe(META, ms(t0, 0)), None);
    assert_eq!(tap.observe(META | SHIFT, ms(t0, 30)), None);
    assert_eq!(tap.observe(META, ms(t0, 80)), None);
    assert_eq!(tap.observe(META | SHIFT, ms(t0, 130)), None);
    assert_eq!(tap.observe(META, ms(t0, 180)), tapped(SHIFT, META));
    // The held modifier is let go afterwards without making a tap of its own.
    assert_eq!(tap.observe(NONE, ms(t0, 260)), None);
}

#[test]
fn a_double_tap_with_a_modifier_held_is_not_the_plain_one() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    for (at, held) in [(0, META), (30, META | SHIFT), (80, META), (130, META | SHIFT)] {
        tap.observe(held, ms(t0, at));
    }
    // `modifiers_changed` only answers a double tap made with nothing else held, so `DoubleShift` does not fire for it.
    let mut plain = DoubleTap::new();
    for (at, held) in [(0, META), (30, META | SHIFT), (80, META), (130, META | SHIFT)] {
        plain.modifiers_changed(held, ms(t0, at));
    }
    assert_eq!(plain.modifiers_changed(META, ms(t0, 180)), None);
    assert_eq!(tap.observe(META, ms(t0, 180)), tapped(SHIFT, META));
}

#[test]
fn the_held_modifier_must_stay_the_same_between_the_two_taps() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.observe(META, ms(t0, 0));
    tap.observe(META | SHIFT, ms(t0, 30));
    tap.observe(META, ms(t0, 80));
    // Meta is let go, and Ctrl is held for the second tap: the pair is not the same gesture.
    tap.observe(NONE, ms(t0, 100));
    tap.observe(CTRL, ms(t0, 110));
    tap.observe(CTRL | SHIFT, ms(t0, 130));
    assert_eq!(tap.observe(CTRL, ms(t0, 180)), None);
}

#[test]
fn a_key_while_a_modifier_is_held_cancels_the_taps() {
    // Cmd+Shift+Z: the chord is not a double tap of Shift, however quickly it is typed twice.
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.observe(META, ms(t0, 0));
    tap.observe(META | SHIFT, ms(t0, 30));
    tap.interrupt();
    tap.observe(META, ms(t0, 80));
    tap.observe(META | SHIFT, ms(t0, 130));
    assert_eq!(tap.observe(META, ms(t0, 180)), None);
}

#[test]
fn a_tap_with_one_held_and_two_others_joining_at_once_is_no_tap() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.observe(META, ms(t0, 0));
    tap.observe(META | SHIFT | CTRL, ms(t0, 30));
    tap.observe(META, ms(t0, 80));
    tap.observe(META | SHIFT, ms(t0, 130));
    assert_eq!(tap.observe(META, ms(t0, 180)), None);
}

#[test]
fn a_modifier_held_long_with_another_is_not_a_tap() {
    let t0 = Instant::now();
    let mut tap = DoubleTap::new();
    tap.observe(META, ms(t0, 0));
    tap.observe(META | SHIFT, ms(t0, 30));
    tap.observe(META, ms(t0, 1000));
    tap.observe(META | SHIFT, ms(t0, 1050));
    assert_eq!(tap.observe(META, ms(t0, 1100)), None);
}
