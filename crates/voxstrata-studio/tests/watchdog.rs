//! The watchdog of `--screenshot` and `--bench`: it ends a window which is not drawn, and never
//! one which is.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use voxstrata_studio::watchdog::{Check, GRACE, Pulse, Stalled, watch};
use voxstrata_studio::{Dataset, StudioApp};

const LOST: &str = "so no picture was saved";

fn s(seconds: f64) -> Duration {
    Duration::from_secs_f64(seconds)
}

#[test]
fn a_window_slow_to_open_is_not_ended_while_it_is_drawn_within_its_wait() {
    // --wait 10: the window takes 7 s to open (a slow store), and is then drawn for 9.9 s
    // more, inside its own wait (which counts from its opening)
    let (start, wait) = (Instant::now(), s(10.0));
    let pulse = Pulse::starting(start);
    assert!(matches!(
        pulse.check(start + s(6.9), wait, GRACE),
        Check::Alive(_)
    ));
    pulse.opened(start + s(7.0));
    for frame in 0..=99 {
        let now = start + s(7.0) + s(0.1) * frame;
        pulse.beat(now);
        assert!(
            matches!(pulse.check(now + s(0.05), wait, GRACE), Check::Alive(_)),
            "ended a window drawn {:?} after the start",
            now - start
        );
    }
}

#[test]
fn a_window_which_is_never_drawn_is_ended_and_said_not_to_be_drawn() {
    let (start, wait) = (Instant::now(), s(10.0));
    let pulse = Pulse::starting(start);
    pulse.opened(start + s(1.0));
    // the clock runs from the window's opening
    assert_eq!(
        pulse.check(start + s(15.9), wait, GRACE),
        Check::Alive(s(0.1))
    );
    assert_eq!(
        pulse.check(start + s(16.0), wait, GRACE),
        Check::Stalled(Stalled::NotDrawn)
    );
    assert_eq!(
        Stalled::NotDrawn.said(wait, LOST),
        "The window was not drawn for more than 10 s, so no picture was saved (a hidden \
         window, or one on a locked screen, is not drawn). Show the window or unlock the \
         screen, then try again. --wait sets how long to wait."
    );
}

#[test]
fn a_window_which_stops_being_drawn_is_ended_too() {
    let (start, wait) = (Instant::now(), s(10.0));
    let pulse = Pulse::starting(start);
    pulse.opened(start + s(1.0));
    pulse.beat(start + s(100.0));
    assert!(matches!(
        pulse.check(start + s(114.9), wait, GRACE),
        Check::Alive(_)
    ));
    assert_eq!(
        pulse.check(start + s(115.0), wait, GRACE),
        Check::Stalled(Stalled::NotDrawn)
    );
}

#[test]
fn a_window_which_does_not_open_is_ended_and_said_not_to_have_opened() {
    let (start, wait) = (Instant::now(), s(10.0));
    let pulse = Pulse::starting(start);
    assert_eq!(
        pulse.check(start + s(15.0), wait, GRACE),
        Check::Stalled(Stalled::NotOpened)
    );
    assert_eq!(
        Stalled::NotOpened.said(wait, "so nothing was measured"),
        "The window took more than 10 s to open, so nothing was measured: its store was slow \
         to open. Check that the store answers, or wait longer with --wait."
    );
}

#[test]
fn a_wait_without_end_never_ends_the_window() {
    let start = Instant::now();
    let pulse = Pulse::starting(start);
    assert!(matches!(
        pulse.check(start + s(1e9), Duration::MAX, GRACE),
        Check::Alive(_)
    ));
}

#[test]
fn the_watching_thread_ends_only_a_window_which_is_no_longer_drawn() {
    // in real time: a wait of 1 s and a grace of 0.5 s
    let (wait, grace) = (s(1.0), s(0.5));
    let start = Instant::now();
    let pulse = Arc::new(Pulse::starting(start));
    let said = Arc::new(Mutex::new(None::<(Duration, String)>));
    let heard = said.clone();
    watch(pulse.clone(), wait, grace, LOST, move |why| {
        *heard.lock().unwrap() = Some((start.elapsed(), why));
    });
    // the window opens after 0.8 s, and is drawn until 2 s after the start
    std::thread::sleep(s(0.8));
    pulse.opened(Instant::now());
    while start.elapsed() < s(2.0) {
        pulse.beat(Instant::now());
        std::thread::sleep(s(0.02));
    }
    assert_eq!(
        *said.lock().unwrap(),
        None,
        "ended a window which was drawn"
    );
    // then it is not drawn any more
    let stopped = start.elapsed();
    while said.lock().unwrap().is_none() {
        assert!(start.elapsed() < s(30.0), "the window was not ended");
        std::thread::sleep(s(0.02));
    }
    let (at, why) = said.lock().unwrap().clone().unwrap();
    assert!(
        at >= stopped + wait,
        "ended early: {at:?} after {stopped:?}"
    );
    assert!(
        why.starts_with("The window was not drawn for more than 1 s, "),
        "{why}"
    );
}

#[test]
fn every_frame_of_the_window_is_a_sign_of_life() {
    // looked at from the future (no instant before now is asked for: a machine started a
    // moment ago has none): with a wait of 10 s, a window with no sign of life since `start`
    // stalls 15 s after it
    let wait = s(10.0);
    let start = Instant::now();
    let pulse = Arc::new(Pulse::starting(start));
    assert_eq!(
        pulse.check(start + s(15.0), wait, GRACE),
        Check::Stalled(Stalled::NotOpened)
    );
    // the window opens a while after the start: a sign of life
    std::thread::sleep(s(0.2));
    let watched = pulse.clone();
    let mut h = Harness::builder()
        .with_size([640.0, 480.0])
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::new(cc, Dataset::synthetic(16, 1, 2))
                .expect("the window")
                .watched(watched)
        });
    let opened = Instant::now();
    assert!(matches!(
        pulse.check(start + s(15.1), wait, GRACE),
        Check::Alive(_)
    ));
    assert_eq!(
        pulse.check(opened + s(15.0), wait, GRACE),
        Check::Stalled(Stalled::NotDrawn)
    );
    // and so is a frame, a while after the window opened
    std::thread::sleep(s(0.2));
    h.step();
    assert!(matches!(
        pulse.check(opened + s(15.1), wait, GRACE),
        Check::Alive(_)
    ));
}
