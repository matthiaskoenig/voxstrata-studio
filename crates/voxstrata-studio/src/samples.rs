//! The samples of the images' values, which say whether an image opens in log and where a log
//! range from 0 starts ([`voxstrata_pipeline::range::Sample`]). A read which fails is tried
//! again as a brick's is, after 0.5, 1 and 2 s; given up after that, until the user asks for
//! the failed reads again.

use std::collections::HashMap;
use std::sync::Arc;

use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::range::{LogHistogram, Sample};
use voxstrata_render::VolumeId;

use crate::reads::Reads;

/// The waits before a sample that failed is taken again, s.
const WAITS: [f64; 3] = [0.5, 1.0, 2.0];

/// A sample to take: of which image, what of it was read, and how often its next brick failed.
struct Wanted {
    /// The number of its [`Samples::take`]: of an image only the newest is told.
    number: u64,
    id: VolumeId,
    name: String,
    source: Arc<dyn BrickSource>,
    sample: Sample,
    failures: usize,
}

type Taken = (Wanted, Result<Option<LogHistogram>, DataError>);

/// The samples being taken, waiting to be taken again and given up.
#[derive(Default)]
pub struct Samples {
    reads: Reads<Taken>,
    /// Those waiting, each with the time it is due, s.
    waiting: Vec<(f64, Wanted)>,
    failed: Vec<Wanted>,
    /// How many were taken, and the number of the newest of each image.
    taken: u64,
    newest: HashMap<VolumeId, u64>,
}

impl Samples {
    /// Take a sample of the values of image `name` of `source`, volume `id`, instead of any
    /// taken of it before: one still being read is left out when it ends.
    pub fn take(&mut self, id: VolumeId, name: &str, source: Arc<dyn BrickSource>) {
        self.waiting.retain(|(_, w)| w.id != id);
        self.failed.retain(|w| w.id != id);
        self.taken += 1;
        self.newest.insert(id, self.taken);
        self.read(Wanted {
            number: self.taken,
            id,
            name: name.to_owned(),
            source,
            sample: Sample::default(),
            failures: 0,
        });
    }

    fn read(&mut self, mut wanted: Wanted) {
        self.reads.spawn(async move {
            let before = wanted.sample.bricks_read();
            let taken = wanted.sample.read(wanted.source.as_ref()).await;
            if wanted.sample.bricks_read() > before {
                wanted.failures = 0;
            }
            (wanted, taken)
        });
    }

    /// The samples taken since the last call, by volume and name; those due at `now` (s) are
    /// taken again.
    pub fn receive(&mut self, now: f64) -> Vec<(VolumeId, String, LogHistogram)> {
        let mut out = Vec::new();
        for (mut wanted, sample) in self.reads.take() {
            if self.newest.get(&wanted.id) != Some(&wanted.number) {
                continue;
            }
            match sample {
                Ok(Some(sample)) => out.push((wanted.id, wanted.name, sample)),
                // nothing is written yet
                Ok(None) => {}
                Err(_) => match WAITS.get(wanted.failures) {
                    Some(wait) => {
                        wanted.failures += 1;
                        self.waiting.push((now + wait, wanted));
                    }
                    None => self.failed.push(wanted),
                },
            }
        }
        let (due, waiting) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|(at, _)| *at <= now);
        self.waiting = waiting;
        for (_, wanted) in due {
            self.read(wanted);
        }
        out
    }

    /// Take the samples given up again.
    pub fn retry_failed(&mut self) {
        for wanted in std::mem::take(&mut self.failed) {
            self.read(Wanted {
                failures: 0,
                ..wanted
            });
        }
    }

    /// How many are being taken or wait to be taken again.
    pub fn pending(&self) -> usize {
        self.reads.in_flight() + self.waiting.len()
    }

    /// The time the next one waiting is due, s.
    pub fn next_due(&self) -> Option<f64> {
        self.waiting.iter().map(|(at, _)| *at).reduce(f64::min)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use voxstrata_data::DataError;
    use voxstrata_data::volume::BrickSource;
    use voxstrata_render::volume::{BrickKey, VolumeGrid};

    use super::Samples;

    /// One brick of the value `value`, read once told to.
    struct Told {
        value: f32,
        told: Mutex<Receiver<()>>,
    }

    impl BrickSource for Told {
        fn grid(&self) -> VolumeGrid {
            VolumeGrid::new([4, 4, 4], 1, 1.0, glam::Vec3::ZERO)
        }
        fn times(&self) -> u32 {
            1
        }
        fn time_values(&self) -> Vec<f64> {
            vec![0.0]
        }
        fn value_range(&self) -> [f32; 2] {
            [0.0, 1.0]
        }
        fn brick(&self, _: BrickKey) -> Result<Vec<f32>, DataError> {
            self.told.lock().unwrap().recv().unwrap();
            Ok(vec![self.value; 8])
        }
    }

    /// A sample taken again while the one before is still read: the values of the older read,
    /// which ends last, are not told.
    #[test]
    fn an_older_sample_which_ends_last_is_left_out() {
        let mut samples = Samples::default();
        let mut tell = Vec::new();
        for value in [1.0, 100.0] {
            let (to, told) = channel();
            tell.push(to);
            samples.take(
                7,
                "dose",
                Arc::new(Told {
                    value,
                    told: Mutex::new(told),
                }),
            );
        }
        let start = Instant::now();
        let mut got = Vec::new();
        for (turn, to) in tell.iter().rev().enumerate() {
            to.send(()).unwrap();
            while samples.pending() > 1 - turn {
                assert!(start.elapsed() < Duration::from_secs(30), "never read");
                got.extend(samples.receive(0.0));
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let lows: Vec<Option<f64>> = got.iter().map(|(_, _, h)| h.quantile(0.5)).collect();
        assert_eq!(lows.len(), 1, "one sample is told: {lows:?}");
        assert!(lows[0].is_some_and(|v| v > 50.0), "the newer: {lows:?}");
    }
}
