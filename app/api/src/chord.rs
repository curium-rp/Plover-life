//! Chording: gathers held keys into one stroke, sent once every key is up.
//!
//! Ported from FalcoType's `HidChord` (app/logic/plover_hid.py). The stroke is
//! the union of every key seen down until all keys are up. Sending part of a
//! chord early, and repeating, is Hold-to-Move's work in `frontend`, from the
//! keys [`Chord::held`] now (`search-engine.md` §9). Several sources (the halves of a split keyboard) share a chord:
//! each one's report replaces only its own held keys.

use plover_backend::PosSet;

#[derive(Debug)]
pub struct Chord<D> {
    held: Vec<(D, PosSet)>,
    chord: PosSet,
    /// Keys held through a reset; they never join the next stroke.
    ignored: PosSet,
}

impl<D> Default for Chord<D> {
    fn default() -> Self {
        Chord { held: Vec::new(), chord: PosSet::EMPTY, ignored: PosSet::EMPTY }
    }
}

impl<D: PartialEq> Chord<D> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every key held on every source.
    pub fn down(&self) -> PosSet {
        self.held.iter().fold(PosSet::EMPTY, |all, (_, keys)| all.union(*keys))
    }

    /// The keys held now that can join a stroke (not those held through a reset).
    pub fn held(&self) -> PosSet {
        self.down().minus(self.ignored)
    }

    /// The keys gathered so far in the open chord.
    pub fn pressed(&self) -> PosSet {
        self.chord
    }

    /// A source's keys now held. Returns the finished stroke once no key is
    /// held anywhere, else `None`.
    pub fn report(&mut self, source: D, keys: PosSet) -> Option<PosSet> {
        match self.held.iter_mut().find(|(d, _)| *d == source) {
            Some(entry) => entry.1 = keys,
            None => self.held.push((source, keys)),
        }
        let down = self.down();
        self.ignored = PosSet::from_iter(self.ignored.iter().filter(|p| down.contains(*p)));
        self.chord = self.chord.union(down.minus(self.ignored));
        if !down.is_empty() || self.chord.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.chord))
    }

    /// A source left. A chord it leaves with no key held is dropped, not sent.
    pub fn forget(&mut self, source: &D) {
        self.held.retain(|(d, _)| d != source);
        if self.down().is_empty() {
            self.chord = PosSet::EMPTY;
            self.ignored = PosSet::EMPTY;
        }
    }

    /// Drops the open chord; keys still held stay out until released.
    pub fn reset(&mut self) {
        self.chord = PosSet::EMPTY;
        self.ignored = self.down();
    }

    pub fn clear(&mut self) {
        self.held.clear();
        self.chord = PosSet::EMPTY;
        self.ignored = PosSet::EMPTY;
    }
}
