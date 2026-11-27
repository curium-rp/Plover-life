//! The order routes are shown in (FalcoType's `ranking.js`,
//! `outline-preference.js` and `lesson-outlines.js`): tiers first, then
//! the Short/Long preference, then the lesson's strokes.

use super::index::Index;
use super::route::{taught, Lead, Path};

/// Short: fewer strokes, then fewer keys, first. Long: more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    #[default]
    Short,
    Long,
}

impl Preference {
    pub fn from_id(id: &str) -> Preference {
        if id.eq_ignore_ascii_case("long") { Preference::Long } else { Preference::Short }
    }
}

/// Sorts paths best first. Phrase briefs follow the dictionary's outlines
/// (phrase mode Auto).
pub fn order(index: &Index, paths: &mut [Path], preference: Preference) {
    let direction: i64 = if preference == Preference::Long { -1 } else { 1 };
    let key = |p: &Path| {
        let commands = p.parts.iter().filter(|part| index.record(part.record).piece == super::index::Piece::Command).map(|part| part.len).sum::<usize>();
        let lexical = (p.steps.len() - commands) as i64;
        let untaught = p.parts.iter().filter(|part| !taught(index, &index.record(part.record).outline)).count();
        (
            [
                p.labelled as i64,
                p.spelled as i64,
                p.repair as i64,
                p.composed as i64,
                p.joined as i64,
                p.phrasing as i64,
                (p.folded && index.lapwing) as i64,
            ],
            lexical * direction,
            lead_rank(p.lead),
            commands,
            p.keys as i64 * direction,
            untaught,
        )
    };
    paths.sort_by_cached_key(key);
}

/// Cap + attach (KPA*) is the preferred capital, then cap (KPA), then upper.
fn lead_rank(lead: Option<Lead>) -> u8 {
    match lead {
        None => 0,
        Some(Lead::CapAttach) => 1,
        Some(Lead::Cap) => 2,
        Some(Lead::Upper) => 3,
        Some(Lead::Lower) => 4,
    }
}
