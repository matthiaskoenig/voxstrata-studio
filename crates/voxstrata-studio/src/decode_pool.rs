//! The book of a decode pool: which worker each read waits for, so that the reads of a worker
//! which stopped fail at once, and whether another is started in its place. The pool itself
//! (the web's workers) is `voxstrata-studio-web`'s; the book has no worker and is tested here.

use std::collections::HashMap;

/// How often in a row a place of the pool is started (the first start counted) before it is
/// given up: a worker which stops as it starts (its script gone, no memory) is not started for
/// ever. An answer says that the place works and the count begins anew.
pub const STARTS: u32 = 3;

/// A place of the pool.
#[derive(Clone, Copy, Debug)]
struct Place {
    /// Whether a worker is running in it.
    alive: bool,
    /// The reads it has not answered.
    in_flight: usize,
    /// How often it was started since its last answer.
    starts: u32,
}

/// What follows a worker's stop ([`Book::stopped`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stopped {
    /// The reads which waited for it: they fail at once.
    pub failed: Vec<u32>,
    /// Whether another worker is started in its place (not after [`STARTS`] in a row).
    pub start: bool,
}

/// The book of a decode pool.
#[derive(Clone, Debug)]
pub struct Book {
    places: Vec<Place>,
    waiting: HashMap<u32, usize>,
    next: u32,
}

impl Book {
    /// The book of a pool of `size` workers, each started once.
    pub fn new(size: usize) -> Book {
        let place = Place {
            alive: true,
            in_flight: 0,
            starts: 1,
        };
        Book {
            places: vec![place; size],
            waiting: HashMap::new(),
            next: 1,
        }
    }

    /// A read asked of the least busy worker alive: its number and the worker's place; none
    /// where no worker is alive.
    pub fn ask(&mut self) -> Option<(u32, usize)> {
        let member = (0..self.places.len())
            .filter(|&i| self.places[i].alive)
            .min_by_key(|&i| self.places[i].in_flight)?;
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        self.places[member].in_flight += 1;
        self.waiting.insert(id, member);
        Some((id, member))
    }

    /// The read `id` was not taken by its worker: it waits for nothing.
    pub fn not_sent(&mut self, id: u32) {
        if let Some(member) = self.waiting.remove(&id) {
            let place = &mut self.places[member];
            place.in_flight = place.in_flight.saturating_sub(1);
        }
    }

    /// The read `id` was answered: the place of its worker, none where it waited for none (its
    /// worker stopped, or it was answered before).
    pub fn answered(&mut self, id: u32) -> Option<usize> {
        let member = self.waiting.remove(&id)?;
        let place = &mut self.places[member];
        place.in_flight = place.in_flight.saturating_sub(1);
        place.starts = 1;
        Some(member)
    }

    /// The worker of place `member` stopped: its reads, and whether another is started (the
    /// book then takes it for running).
    pub fn stopped(&mut self, member: usize) -> Stopped {
        let Some(place) = self.places.get_mut(member) else {
            return Stopped::default();
        };
        let start = place.alive && place.starts < STARTS;
        place.alive = start;
        place.in_flight = 0;
        if start {
            place.starts += 1;
        }
        let failed: Vec<u32> = self
            .waiting
            .iter()
            .filter(|(_, m)| **m == member)
            .map(|(id, _)| *id)
            .collect();
        for id in &failed {
            self.waiting.remove(id);
        }
        Stopped { failed, start }
    }

    /// The worker of place `member` could not be started: the place reads nothing.
    pub fn not_started(&mut self, member: usize) {
        if let Some(place) = self.places.get_mut(member) {
            place.alive = false;
        }
    }
}
