//! Playback, as voxstrata-viewer plays (`voxel/ui/playback.ts`, `src/ui/shell-playback.ts`): one
//! output time after the other at the speed (output times per second) on a fixed beat, a step
//! only once the next time can be shown (its bricks arrived); a step that waited for its time
//! starts the beat again from itself, so the clock slows to what the store delivers instead of
//! catching up in a burst, and the note says by how much. After the last time the first again
//! while looping, else the end (Play there shows the first at once). It holds while the time is
//! dragged; a time chosen, a new speed and the end of a hold start the beat again from there.
//!
//! A store with a movie plays in the time it simulates ([`Playback::keep_time`]): its movie
//! times are dense where the run changes fast and sparse where it does not, so a step between
//! two of them takes as many beats as it has of the movie's shortest step, and the speed is that
//! many of those steps per second throughout. A step over five times the simulated time takes
//! five times as long, instead of the run seeming to speed up where its movie is sparse.

/// Playback's speeds, output times per second.
pub const SPEEDS: [f32; 5] = [0.5, 1.0, 2.0, 5.0, 10.0];

/// Playback's speed until another is chosen.
pub const DEFAULT_SPEED: f32 = 2.0;

/// The most output times loaded ahead of the one shown.
pub const MOST_AHEAD: u32 = 8;

/// A step this much (of the interval) after its beat counts as late.
const LATE: f64 = 0.1;

/// The steps whose intervals tell whether playback keeps the speed.
const STEPS_KEPT: usize = 4;

/// A step this close before its beat is taken in the frame at hand (half a 60 Hz frame), s.
const EARLY: f64 = 0.008;

/// What a frame of playback did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do: not playing, not due, or held.
    Hold,
    /// The time shown became this one.
    Advance(u32),
    /// A step is due, and its time has not arrived past the late margin: the store is slower than
    /// the speed ([`Playback::note`] says so).
    TooSlow,
}

/// The beat of playback.
#[derive(Clone, Debug)]
struct Clock {
    /// When the next step is due, s.
    due: f64,
    /// When the last step was taken (or the clock started), s.
    last: f64,
    /// The intervals of the last steps, s per beat.
    intervals: Vec<f64>,
    /// Whether each of the last steps waited for its time past the late margin.
    waited: Vec<bool>,
}

/// Playback of the output times of a window.
#[derive(Clone, Debug)]
pub struct Playback {
    /// Whether it plays.
    pub playing: bool,
    /// After the last time the first again.
    pub looping: bool,
    /// Output times per second (one of [`SPEEDS`]).
    pub speed: f32,
    /// The time index shown.
    pub time: u32,
    /// The time is being dragged: playback waits.
    pub hold: bool,
    /// The window is hidden (minimised or occluded, or its page hidden): playback waits, and
    /// goes on from where it held once shown. (eframe runs no ui pass for such a window, so
    /// playback waits there anyway; this holds it in a pass run all the same, as for a
    /// screenshot natively, or in a test.)
    pub hidden: bool,
    /// The output times there are (written).
    pub count: u32,
    clock: Option<Clock>,
    /// The beats the step from each time to the next takes, where the store plays in the time
    /// it simulates ([`Playback::keep_time`]); empty: every step one beat.
    beats: Vec<f64>,
    /// The speed the clock was started at.
    clock_speed: f32,
    /// A frame found the step due before its time had arrived.
    waited: bool,
    /// The time of the last frame, s.
    seen: f64,
}

/// `v` as the viewer writes a rate: to two significant digits, without trailing zeros.
fn rate(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return format!("{v}");
    }
    let digits = 1 - v.abs().log10().floor() as i32;
    let scale = 10f64.powi(digits);
    let rounded = (v * scale).round() / scale;
    let text = format!("{:.*}", digits.max(0) as usize, rounded);
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

impl Playback {
    /// Paused at the first of `count` times, looping, at the default speed.
    pub fn new(count: u32) -> Playback {
        Playback {
            playing: false,
            looping: true,
            speed: DEFAULT_SPEED,
            time: 0,
            hold: false,
            hidden: false,
            count,
            clock: None,
            beats: Vec::new(),
            clock_speed: DEFAULT_SPEED,
            waited: false,
            seen: 0.0,
        }
    }

    /// The length of a beat at the speed, s.
    fn interval(&self) -> f64 {
        1.0 / f64::from(self.speed.max(1e-3))
    }

    /// The beats the step from time `t` to the next takes: one, but between two times of a
    /// movie ([`Playback::keep_time`]).
    fn beats(&self, t: u32) -> f64 {
        self.beats.get(t as usize).copied().unwrap_or(1.0)
    }

    /// Play the times `times` (s, increasing) in the time they simulate between `from` and
    /// `until` (a movie's first and last time): there a step takes as many beats as it has of
    /// `step` (the movie's shortest step, s), so the speed is that many such steps per second.
    /// A step before or after (the output times past the end of a movie) takes one beat, as does
    /// the step from the last time to the first.
    pub fn keep_time(&mut self, times: &[f64], step: f64, from: f64, until: f64) {
        let within = |t: f64| from <= t && t <= until;
        self.beats = times
            .windows(2)
            .map(|w| match (w[1] - w[0]) / step {
                beats if within(w[0]) && within(w[1]) && beats.is_finite() && beats > 0.0 => beats,
                _ => 1.0,
            })
            .collect();
        self.clock = None;
    }

    /// Play one time after the other, each step one beat (a store without a movie).
    pub fn keep_steps(&mut self) {
        self.beats = Vec::new();
        self.clock = None;
    }

    /// The time after `t`: after the last the first while looping, else none.
    fn after(&self, t: u32) -> Option<u32> {
        if t + 1 < self.count {
            Some(t + 1)
        } else if self.looping && self.count > 1 {
            Some(0)
        } else {
            None
        }
    }

    /// Play or pause at `now` (s). Play at the last time with looping off shows the first.
    pub fn toggle(&mut self, now: f64) {
        self.playing = !self.playing;
        if self.playing && !self.looping && self.time + 1 >= self.count {
            self.time = 0;
        }
        self.restart(now);
    }

    /// The beat starts again at `now` (s): after a hold, a time chosen, a new speed.
    pub fn restart(&mut self, now: f64) {
        self.clock = self.playing.then(|| Clock {
            due: now + self.interval() * self.beats(self.time),
            last: now,
            intervals: Vec::new(),
            waited: Vec::new(),
        });
        self.clock_speed = self.speed;
        self.waited = false;
    }

    /// Show time `t` (chosen by the user): the beat starts again from it.
    pub fn show(&mut self, t: u32, now: f64) {
        self.time = t.min(self.count.saturating_sub(1));
        self.restart(now);
    }

    /// A frame at `now` (s); `ready(t)`: whether time `t` can be shown (its bricks arrived).
    pub fn tick(&mut self, now: f64, ready: impl Fn(u32) -> bool) -> Step {
        self.seen = now;
        if !self.playing || self.count < 2 {
            self.clock = None;
            return Step::Hold;
        }
        if self.hold || self.hidden {
            self.clock = None;
            return Step::Hold;
        }
        if self.clock.is_none() || self.clock_speed != self.speed {
            self.restart(now);
            return Step::Hold;
        }
        // the step from the time shown, and the one after it
        let beats = self.beats(self.time);
        let interval = self.interval() * beats;
        let Some(next) = self.after(self.time) else {
            self.playing = false;
            self.clock = None;
            return Step::Hold;
        };
        let clock = self.clock.as_mut().expect("a clock while playing");
        if now < clock.due - EARLY {
            return Step::Hold;
        }
        if ready(next) {
            clock.intervals.push((now - clock.last) / beats);
            if clock.intervals.len() > STEPS_KEPT {
                clock.intervals.remove(0);
            }
            clock.last = now;
            let behind = now - clock.due;
            let store = self.waited && behind > LATE * interval;
            clock.waited.push(store);
            if clock.waited.len() > STEPS_KEPT {
                clock.waited.remove(0);
            }
            let from = if store || behind > interval {
                now
            } else {
                clock.due
            };
            self.waited = false;
            self.time = next;
            let following = self.interval() * self.beats(next);
            self.clock.as_mut().expect("a clock while playing").due = from + following;
            return Step::Advance(next);
        }
        self.waited = true;
        if now - clock.last > (1.0 + LATE) * interval {
            Step::TooSlow
        } else {
            Step::Hold
        }
    }

    /// The rate the last steps kept (beats per second), where it falls short of the speed by
    /// more than the late margin and one of them waited for its time.
    fn slower(&self) -> Option<f64> {
        let clock = self.clock.as_ref()?;
        if clock.intervals.len() < STEPS_KEPT || !clock.waited.iter().any(|&w| w) {
            return None;
        }
        let mean = clock.intervals.iter().sum::<f64>() / clock.intervals.len() as f64;
        (mean > (1.0 + LATE) * self.interval()).then(|| 1.0 / mean)
    }

    /// What playback has to say: the store cannot keep the speed (playing slower, or waiting
    /// for the next time); none while it keeps up.
    pub fn note(&self) -> Option<String> {
        let clock = self.clock.as_ref()?;
        let cannot = format!("The store cannot keep {}/s", rate(f64::from(self.speed)));
        if let Some(slower) = self.slower() {
            return Some(format!("{cannot}: playing at {}/s.", rate(slower)));
        }
        let step = self.interval() * self.beats(self.time);
        let waiting = self.waited && self.seen - clock.last > (1.0 + LATE) * step;
        waiting.then(|| format!("{cannot}: waiting for the next time."))
    }

    /// The time playback shows next (none: it ends at the one shown).
    pub fn next(&self) -> Option<u32> {
        self.after(self.time)
    }

    /// The times to load ahead of the one shown, nearest first: a second's worth at the speed,
    /// at most [`MOST_AHEAD`] and as many as `budget` bytes hold at `bytes_per_time` each.
    pub fn ahead(&self, budget: u64, bytes_per_time: u64) -> Vec<u32> {
        let by_speed = (self.speed.ceil() as u32).clamp(1, MOST_AHEAD);
        let by_budget = (budget / bytes_per_time.max(1)).min(u64::from(MOST_AHEAD)) as u32;
        let k = by_speed.min(by_budget);
        let mut out = Vec::new();
        let mut at = self.time;
        for _ in 0..k {
            match self.after(at) {
                Some(t) if t != self.time => {
                    out.push(t);
                    at = t;
                }
                _ => break,
            }
        }
        out
    }
}
