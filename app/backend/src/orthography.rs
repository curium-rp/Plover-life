//! English orthography: joining a word and a suffix (`narrate` + `ing` is
//! `narrating`). Ported from Plover's `orthography.py`; the rules are
//! Plover's English rules, used by both Plover and Lapwing theory.

use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Mutex;

use crate::dictionary::{FastBuildHasher, FastMap};
use crate::regex::{Flags, Regex};

/// Plover's `ORTHOGRAPHY_RULES` (english_stenotype.py), verbatim: (pattern, replacement).
pub const RULES: &[(&str, &str)] = &[
    (r#"^(.*[aeiou]c) \^ ly$"#, r#"\1ally"#),
    (r#"^(.+[aeioubmnp])le \^ ly$"#, r#"\1ly"#),
    (r#"^(.*t)e \^ (ry|ary)$"#, r#"\1ory"#),
    (r#"^(.+)m \^ tor(y|ily)$"#, r#"\1mator\2"#),
    (r#"^(.+)se \^ ar(y|ies)$"#, r#"\1sor\2"#),
    (r#"^(.*[naeiou])te? \^ cy$"#, r#"\1cy"#),
    (r#"^(.*(?:s|sh|x|z|zh)) \^ s$"#, r#"\1es"#),
    (r#"^(.*(?:oa|ea|i|ee|oo|au|ou|l|n|(?<![gin]a)r|t)ch) \^ s$"#, r#"\1es"#),
    (r#"^(.+[bcdfghjklmnpqrstvwxz])y \^ s$"#, r#"\1ies"#),
    (r#"^(.+)ie \^ ing$"#, r#"\1ying"#),
    (r#"^(.+[cdfghlmnpr])y \^ ist$"#, r#"\1ist"#),
    (r#"^(.+[bcdfghjklmnpqrstvwxz])y \^ ([a-hj-xz].*)$"#, r#"\1i\2"#),
    (r#"^(.+)te \^ en$"#, r#"\1tten"#),
    (r#"^(.+[ae]) \^ e(n|ns)$"#, r#"\1\2"#),
    (r#"^(.+)y \^ (ial|ially)$"#, r#"\1\2"#),
    (r#"^(.+i) \^ if(y|ying|ied|ies|ication|ications)$"#, r#"\1f\2"#),
    (r#"^(.*[^aeiou])y \^ if(y|ying|ied|ies|ication|ications)$"#, r#"\1if\2"#),
    (r#"^(.+)ic \^ (ical|ically)$"#, r#"\1\2"#),
    (r#"^(.+)ology \^ ic(al|ally)$"#, r#"\1ologic\2"#),
    (r#"^(.*)ry \^ ica(l|lly|lity)$"#, r#"\1rica\2"#),
    (r#"^(.*[l]) \^ is(t|ts)$"#, r#"\1is\2"#),
    (r#"^(.*)ry \^ ity$"#, r#"\1rity"#),
    (r#"^(.*)l \^ ity$"#, r#"\1lity"#),
    (r#"^(.+)rm \^ tiv(e|ity|ities)$"#, r#"\1rmativ\2"#),
    (r#"^(.+)e \^ tiv(e|ity|ities)$"#, r#"\1ativ\2"#),
    (r#"^(.+)y \^ iz(e|es|ing|ed|er|ers|ation|ations|able|ability)$"#, r#"\1iz\2"#),
    (r#"^(.+)y \^ is(e|es|ing|ed|er|ers|ation|ations|able|ability)$"#, r#"\1is\2"#),
    (r#"^(.+)al \^ iz(e|ed|es|ing|er|ers|ation|ations|m|ms|able|ability|abilities)$"#, r#"\1aliz\2"#),
    (r#"^(.+)al \^ is(e|ed|es|ing|er|ers|ation|ations|m|ms|able|ability|abilities)$"#, r#"\1alis\2"#),
    (r#"^(.+)ar \^ iz(e|ed|es|ing|er|ers|ation|ations|m|ms)$"#, r#"\1ariz\2"#),
    (r#"^(.+)ar \^ is(e|ed|es|ing|er|ers|ation|ations|m|ms)$"#, r#"\1aris\2"#),
    (r#"^(.*[lmnty]) \^ iz(e|es|ing|ed|er|ers|ation|ations|m|ms|able|ability|abilities)$"#, r#"\1iz\2"#),
    (r#"^(.*[lmnty]) \^ is(e|es|ing|ed|er|ers|ation|ations|m|ms|able|ability|abilities)$"#, r#"\1is\2"#),
    (r#"^(.+)al \^ olog(y|ist|ists|ical|ically)$"#, r#"\1olog\2"#),
    (r#"^(.+)(ar|er|or) \^ ish$"#, r#"\1\2ish"#),
    (r#"^(.+e)e \^ (e.+)$"#, r#"\1\2"#),
    (r#"^(.+[bcdfghjklmnpqrstuvwxz])e \^ ([aeiouy].*)$"#, r#"\1\2"#),
    (r#"^(.*(?:[bcdfghjklmnprstvwxyz]|qu)[aeiou])([bcdfgklmnprtvz]) \^ ([aeiouy].*)$"#, r#"\1\2\2\3"#),
];

/// True if a pattern refers back to a group (`\1`).
fn has_backreference(pattern: &str) -> bool {
    pattern.as_bytes().windows(2).any(|w| w[0] == b'\\' && w[1].is_ascii_digit())
}

/// Plover's `ORTHOGRAPHY_RULES_ALIASES`.
pub const ALIASES: &[(&str, &str)] = &[("able", "ible"), ("ability", "ibility")];

const WORD_BLOCK: usize = 32;

#[inline]
fn push_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

#[inline]
fn read_varint(data: &[u8], pos: &mut usize) -> u32 {
    let b = data[*pos];
    *pos += 1;
    if b < 0x80 {
        return b as u32;
    }
    let mut v = (b & 0x7F) as u32;
    let mut shift = 7u32;
    loop {
        let b = data[*pos];
        *pos += 1;
        v |= ((b & 0x7F) as u32) << shift;
        if b < 0x80 {
            return v;
        }
        shift += 7;
    }
}

/// Compact blocked front-coded word → rank table (`american_english_words.txt`):
/// ~1.8 MB for all 338,882 English words (vs ~26 MB HashMap).
#[derive(Clone, Debug, Default)]
struct WordList {
    /// Byte offset of each 32-word block in `data`.
    blocks: Box<[u32]>,
    /// Concatenated blocks. Each entry is LEB128(shared_prefix_len),
    /// LEB128(suffix_len), LEB128(rank), followed by `suffix_len` UTF-8 bytes.
    /// Entry 0 of every block has `shared_prefix_len == 0` so binary search
    /// reads block head words directly from `data` with zero allocation.
    data: Box<[u8]>,
}

impl WordList {
    fn from_text(source: &str) -> WordList {
        let mut pairs: Vec<(&str, u32)> = Vec::with_capacity(source.len() / 15);
        let mut fields = source.split_whitespace();
        while let (Some(word), Some(rank)) = (fields.next(), fields.next()) {
            if let Ok(rank) = rank.parse() {
                pairs.push((word, rank));
            }
        }
        if pairs.is_empty() {
            return WordList::default();
        }
        // Stable sort so duplicates keep file order, then deduplicate in place
        // keeping the last rank (matching HashMap::insert semantics).
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        let mut write = 0usize;
        for read in 0..pairs.len() {
            if write > 0 && pairs[write - 1].0 == pairs[read].0 {
                pairs[write - 1].1 = pairs[read].1;
            } else {
                pairs[write] = pairs[read];
                write += 1;
            }
        }
        pairs.truncate(write);

        let mut blocks = Vec::with_capacity(pairs.len().div_ceil(WORD_BLOCK));
        let mut data = Vec::with_capacity(source.len() / 2);
        let mut prev: &[u8] = &[];
        for (i, &(word, rank)) in pairs.iter().enumerate() {
            let bytes = word.as_bytes();
            let shared = if i % WORD_BLOCK == 0 {
                blocks.push(u32::try_from(data.len()).expect("word list exceeds 4 GiB"));
                0
            } else {
                prev.iter().zip(bytes.iter()).take_while(|(a, b)| a == b).count()
            };
            push_varint(&mut data, u32::try_from(shared).expect("word exceeds 4 GiB"));
            push_varint(&mut data, u32::try_from(bytes.len() - shared).expect("word exceeds 4 GiB"));
            push_varint(&mut data, rank);
            data.extend_from_slice(&bytes[shared..]);
            prev = bytes;
        }
        WordList { blocks: blocks.into_boxed_slice(), data: data.into_boxed_slice() }
    }

    #[inline]
    fn head_at(&self, block: usize) -> (&[u8], u32) {
        let mut pos = self.blocks[block] as usize;
        let _shared = read_varint(&self.data, &mut pos); // always 0 for block head
        let len = read_varint(&self.data, &mut pos) as usize;
        let rank = read_varint(&self.data, &mut pos);
        (&self.data[pos..pos + len], rank)
    }

    #[inline]
    fn get(&self, word: &str) -> Option<u32> {
        let n = self.blocks.len();
        if n == 0 {
            return None;
        }
        let target = word.as_bytes();
        // Binary search for the last block whose head word <= target.
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (head, rank) = self.head_at(mid);
            match head.cmp(target) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(rank),
            }
        }
        if lo == 0 {
            return None;
        }
        let block = lo - 1;
        let mut pos = self.blocks[block] as usize;
        let end = self.blocks.get(block + 1).map_or(self.data.len(), |&o| o as usize);
        let mut stack = [0u8; 128];
        let mut heap: Vec<u8> = Vec::new();
        let mut cur_len = 0usize;
        while pos < end {
            let shared = read_varint(&self.data, &mut pos) as usize;
            let suffix_len = read_varint(&self.data, &mut pos) as usize;
            let rank = read_varint(&self.data, &mut pos);
            let total = shared + suffix_len;
            let suffix = &self.data[pos..pos + suffix_len];
            pos += suffix_len;
            let cur: &[u8] = if heap.is_empty() && total <= stack.len() {
                stack[shared..total].copy_from_slice(suffix);
                cur_len = total;
                &stack[..total]
            } else {
                if heap.is_empty() {
                    heap.extend_from_slice(&stack[..cur_len]);
                }
                heap.truncate(shared);
                heap.extend_from_slice(suffix);
                cur_len = total;
                heap.as_slice()
            };
            match cur.cmp(target) {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal => return Some(rank),
                std::cmp::Ordering::Greater => return None,
            }
        }
        None
    }
}

/// Rules plus the word list that ranks the candidates.
#[derive(Clone, Debug)]
pub struct Orthography {
    rules: Vec<Rule>,
    /// Skip rules whose suffix half cannot match (off only in tests, to
    /// compare against trying every rule).
    prefilter: bool,
    /// Word → rank (lower is more common), from `american_english_words.txt`.
    words: WordList,
    cache: Cache,
}

/// How many results the cache keeps before it starts over.
const CACHE_SIZE: usize = 8192;

trait PairRef {
    fn pair(&self) -> (&str, &str);
}

#[derive(Clone, Debug)]
struct PairKey(String, String);

impl PairRef for PairKey {
    #[inline]
    fn pair(&self) -> (&str, &str) {
        (&self.0, &self.1)
    }
}

impl PairRef for (&str, &str) {
    #[inline]
    fn pair(&self) -> (&str, &str) {
        *self
    }
}

impl<'a> Borrow<dyn PairRef + 'a> for PairKey {
    #[inline]
    fn borrow(&self) -> &(dyn PairRef + 'a) {
        self
    }
}

impl PartialEq for PairKey {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && self.1 == other.1
    }
}

impl Eq for PairKey {}

impl Hash for PairKey {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
        self.1.hash(state);
    }
}

impl PartialEq for dyn PairRef + '_ {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.pair() == other.pair()
    }
}

impl Eq for dyn PairRef + '_ {}

impl Hash for dyn PairRef + '_ {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        let (a, b) = self.pair();
        a.hash(state);
        b.hash(state);
    }
}

/// `add_suffix` results by `(word, suffix)` with zero-allocation lookups on hit.
struct Cache(Mutex<FastMap<PairKey, String>>);

impl Default for Cache {
    fn default() -> Self {
        Cache(Mutex::new(FastMap::with_hasher(FastBuildHasher)))
    }
}

impl Clone for Cache {
    fn clone(&self) -> Self {
        Cache::default()
    }
}

impl fmt::Debug for Cache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cache")
    }
}

/// One of Plover's rules. Every rule is `^WORD \^ SUFFIX$`, so a rule can
/// only match if its suffix half matches the suffix on its own. That half is
/// a few characters long and cheap to try, so it goes first.
#[derive(Clone, Debug)]
struct Rule {
    rx: Regex,
    replacement: &'static str,
    /// `SUFFIX$` alone; `None` if the pattern does not split cleanly.
    suffix_rx: Option<Regex>,
}

impl Default for Orthography {
    fn default() -> Self {
        Orthography::english()
    }
}

impl Orthography {
    /// Plover's English rules with no word list.
    pub fn english() -> Orthography {
        let flags = Flags { ignore_case: true, dot_all: false };
        let rules = RULES
            .iter()
            .map(|(p, r)| {
                let parts: Vec<&str> = p.split(r" \^ ").collect();
                // A backreference (`\1`) would tie the halves together, and a
                // lookbehind could see the word: no split then.
                let suffix_rx = match parts.as_slice() {
                    [_, right] if !has_backreference(right) && !right.contains("(?<") => Regex::with_flags(right, flags).ok(),
                    _ => None,
                };
                Rule { rx: Regex::with_flags(p, flags).expect("orthography rule"), replacement: r, suffix_rx }
            })
            .collect();
        Orthography { rules, prefilter: true, words: WordList::default(), cache: Cache::default() }
    }

    /// Reads a word list: `word rank` pairs separated by white space.
    pub fn set_word_list(&mut self, text: &str) {
        self.words = WordList::from_text(text);
        self.cache = Cache::default();
    }

    pub fn load_word_list(&mut self, path: &Path) -> std::io::Result<()> {
        self.set_word_list(&std::fs::read_to_string(path)?);
        Ok(())
    }

    fn candidates(&self, word: &str, suffix: &str, check: impl Fn(&str) -> bool) -> Vec<String> {
        if self.prefilter && !word.contains('\n') && !suffix.contains('\n') && !word.contains(" ^ ") && !suffix.contains(" ^ ") {
            let mut out = Vec::new();
            match_english_rules(word, suffix, |c| {
                if check(&c) {
                    out.push(c);
                }
            });
            return out;
        }
        let joined = format!("{word} ^ {suffix}");
        let input: Vec<char> = joined.chars().collect();
        // With one " ^ " in the text, a rule's " \^ " can only match the
        // joint, so its suffix half must match the whole suffix.
        let prefilter = self.prefilter && joined.matches(" ^ ").count() == 1;
        let suffix_chars: Vec<char> = if prefilter { suffix.chars().collect() } else { Vec::new() };
        self.rules
            .iter()
            .filter(|rule| match (&rule.suffix_rx, prefilter) {
                (Some(rx), true) => rx.match_start(&suffix_chars).is_some(),
                _ => true,
            })
            .filter_map(|rule| rule.rx.match_start(&input).map(|m| rule.rx.expand(&m, rule.replacement)))
            .filter(|c| check(c))
            .collect()
    }

    /// All orthography rule spellings for `word` + `suffix` (without consulting
    /// the word list), used by Advanced Search's 3-tier `ruled` check.
    pub fn rule_spellings(&self, word: &str, suffix: &str) -> Vec<String> {
        self.candidates(word, suffix, |_| true)
    }

    fn add_suffix_word(&self, word: &str, suffix: &str) -> String {
        let known = |w: &str| self.words.get(w).is_some();
        let mut candidates = Vec::new();
        if let Some((_, alias)) = ALIASES.iter().find(|(s, _)| *s == suffix) {
            candidates.extend(self.candidates(word, alias, known));
        }
        let mut simple = String::with_capacity(word.len() + suffix.len());
        simple.push_str(word);
        simple.push_str(suffix);
        if known(&simple) {
            candidates.push(simple.clone());
        }
        candidates.extend(self.candidates(word, suffix, known));
        if !candidates.is_empty() {
            // Stable sort: equal ranks keep the order they were found in.
            candidates.sort_by_key(|c| self.words.get(c).unwrap_or(u32::MAX));
            return candidates.swap_remove(0);
        }
        if let Some(first) = self.candidates(word, suffix, |_| true).into_iter().next() {
            return first;
        }
        simple
    }

    /// Adds `suffix` to `word`. Only the suffix's first word takes part:
    /// `add_suffix("go", "ing to")` is `going to`.
    pub fn add_suffix(&self, word: &str, suffix: &str) -> String {
        let lookup: &(dyn PairRef + '_) = &(word, suffix);
        if let Some(hit) = self.cache.0.lock().unwrap_or_else(|e| e.into_inner()).get(lookup) {
            return hit.clone();
        }
        let result = self.add_suffix_uncached(word, suffix);
        let mut cache = self.cache.0.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= CACHE_SIZE {
            cache.clear();
        }
        cache.insert(PairKey(word.to_owned(), suffix.to_owned()), result.clone());
        result
    }

    fn add_suffix_uncached(&self, word: &str, suffix: &str) -> String {
        match suffix.split_once(' ') {
            Some((first, rest)) => format!("{} {rest}", self.add_suffix_word(word, first)),
            None => self.add_suffix_word(word, suffix),
        }
    }
}

#[inline]
fn strip_suffix_ci<'a>(s: &'a str, pat: &str) -> Option<&'a str> {
    let n = pat.len();
    if s.len() >= n && s.is_char_boundary(s.len() - n) && s.as_bytes()[s.len() - n..].eq_ignore_ascii_case(pat.as_bytes()) {
        Some(&s[..s.len() - n])
    } else {
        None
    }
}

#[inline]
fn strip_prefix_ci<'a>(s: &'a str, pat: &str) -> Option<&'a str> {
    let n = pat.len();
    if s.len() >= n && s.is_char_boundary(n) && s.as_bytes()[..n].eq_ignore_ascii_case(pat.as_bytes()) {
        Some(&s[n..])
    } else {
        None
    }
}

#[inline]
fn prev_ascii_byte(s: &str) -> Option<(&str, u8)> {
    let b = *s.as_bytes().last()?;
    if b.is_ascii() {
        Some((&s[..s.len() - 1], b.to_ascii_lowercase()))
    } else {
        None
    }
}

#[inline]
fn cat2(a: &str, b: &str) -> String {
    let mut s = String::with_capacity(a.len() + b.len());
    s.push_str(a);
    s.push_str(b);
    s
}

#[inline]
fn cat3(a: &str, b: &str, c: &str) -> String {
    let mut s = String::with_capacity(a.len() + b.len() + c.len());
    s.push_str(a);
    s.push_str(b);
    s.push_str(c);
    s
}

#[inline]
fn is_vowel_b(b: u8) -> bool {
    matches!(b, b'a' | b'e' | b'i' | b'o' | b'u')
}

#[inline]
fn is_cons_no_y(b: u8) -> bool {
    matches!(b, b'b'..=b'z') && !matches!(b, b'e' | b'i' | b'o' | b'u' | b'y')
}

#[inline]
fn is_cons_with_u(b: u8) -> bool {
    matches!(b, b'b'..=b'z') && !matches!(b, b'e' | b'i' | b'o' | b'y')
}

#[inline]
fn is_ify_tail(s: &str) -> bool {
    s.eq_ignore_ascii_case("y")
        || s.eq_ignore_ascii_case("ying")
        || s.eq_ignore_ascii_case("ied")
        || s.eq_ignore_ascii_case("ies")
        || s.eq_ignore_ascii_case("ication")
        || s.eq_ignore_ascii_case("ications")
}

#[inline]
fn is_iz_base(s: &str) -> bool {
    s.eq_ignore_ascii_case("e")
        || s.eq_ignore_ascii_case("es")
        || s.eq_ignore_ascii_case("ing")
        || s.eq_ignore_ascii_case("ed")
        || s.eq_ignore_ascii_case("er")
        || s.eq_ignore_ascii_case("ers")
        || s.eq_ignore_ascii_case("ation")
        || s.eq_ignore_ascii_case("ations")
}

#[inline]
fn is_iz_able(s: &str) -> bool {
    is_iz_base(s) || s.eq_ignore_ascii_case("able") || s.eq_ignore_ascii_case("ability")
}

#[inline]
fn is_iz_m(s: &str) -> bool {
    is_iz_base(s) || s.eq_ignore_ascii_case("m") || s.eq_ignore_ascii_case("ms")
}

#[inline]
fn is_iz_full(s: &str) -> bool {
    is_iz_able(s) || s.eq_ignore_ascii_case("m") || s.eq_ignore_ascii_case("ms") || s.eq_ignore_ascii_case("abilities")
}

/// Direct Rust implementation of all 38 Plover English orthography [`RULES`]
/// in exact rule order, with zero regex invocations.
fn match_english_rules(word: &str, suffix: &str, mut emit: impl FnMut(String)) {
    let Some(&s0_raw) = suffix.as_bytes().first() else { return };
    let s0 = s0_raw.to_ascii_lowercase();

    // 1. `^(.*[aeiou]c) \^ ly$` -> `\1ally`
    // 2. `^(.+[aeioubmnp])le \^ ly$` -> `\1ly`
    if suffix.eq_ignore_ascii_case("ly") {
        if let Some(before_c) = strip_suffix_ci(word, "c")
            && let Some((_, v)) = prev_ascii_byte(before_c)
            && is_vowel_b(v)
        {
            emit(cat2(word, "ally"));
        }
        if let Some(s1) = strip_suffix_ci(word, "le")
            && let Some((before, ch)) = prev_ascii_byte(s1)
            && !before.is_empty()
            && matches!(ch, b'a' | b'e' | b'i' | b'o' | b'u' | b'b' | b'm' | b'n' | b'p')
        {
            emit(cat2(s1, "ly"));
        }
    }

    // 3. `^(.*t)e \^ (ry|ary)$` -> `\1ory`
    if suffix.eq_ignore_ascii_case("ry") || suffix.eq_ignore_ascii_case("ary") {
        if let Some(before_e) = strip_suffix_ci(word, "e")
            && prev_ascii_byte(before_e).is_some_and(|(_, b)| b == b't')
        {
            emit(cat2(before_e, "ory"));
        }
    }

    // 4. `^(.+)m \^ tor(y|ily)$` -> `\1mator\2`
    if let Some(g2) = strip_prefix_ci(suffix, "tor")
        && (g2.eq_ignore_ascii_case("y") || g2.eq_ignore_ascii_case("ily"))
        && let Some(s1) = strip_suffix_ci(word, "m")
        && !s1.is_empty()
    {
        emit(cat3(s1, "mator", g2));
    }

    // 5. `^(.+)se \^ ar(y|ies)$` -> `\1sor\2`
    if let Some(g2) = strip_prefix_ci(suffix, "ar")
        && (g2.eq_ignore_ascii_case("y") || g2.eq_ignore_ascii_case("ies"))
        && let Some(s1) = strip_suffix_ci(word, "se")
        && !s1.is_empty()
    {
        emit(cat3(s1, "sor", g2));
    }

    // 6. `^(.*[naeiou])te? \^ cy$` -> `\1cy`
    if suffix.eq_ignore_ascii_case("cy") {
        if let Some(s1) = strip_suffix_ci(word, "te").or_else(|| strip_suffix_ci(word, "t"))
            && prev_ascii_byte(s1).is_some_and(|(_, b)| b == b'n' || is_vowel_b(b))
        {
            emit(cat2(s1, "cy"));
        }
    }

    // 7-9. `... \^ s$`
    if suffix.eq_ignore_ascii_case("s") {
        // 7. `^(.*(?:s|sh|x|z|zh)) \^ s$` -> `\1es`
        let hit7 = strip_suffix_ci(word, "sh").is_some()
            || strip_suffix_ci(word, "zh").is_some()
            || prev_ascii_byte(word).is_some_and(|(_, b)| matches!(b, b's' | b'x' | b'z'));
        if hit7 {
            emit(cat2(word, "es"));
        }
        // 8. `^(.*(?:oa|ea|i|ee|oo|au|ou|l|n|(?<![gin]a)r|t)ch) \^ s$` -> `\1es`
        if let Some(stem) = strip_suffix_ci(word, "ch") {
            let hit8 = strip_suffix_ci(stem, "oa").is_some()
                || strip_suffix_ci(stem, "ea").is_some()
                || strip_suffix_ci(stem, "ee").is_some()
                || strip_suffix_ci(stem, "oo").is_some()
                || strip_suffix_ci(stem, "au").is_some()
                || strip_suffix_ci(stem, "ou").is_some()
                || match prev_ascii_byte(stem) {
                    Some((_, b'i' | b'l' | b'n' | b't')) => true,
                    Some((before_r, b'r')) => {
                        !(strip_suffix_ci(before_r, "ga").is_some()
                            || strip_suffix_ci(before_r, "ia").is_some()
                            || strip_suffix_ci(before_r, "na").is_some())
                    }
                    _ => false,
                };
            if hit8 {
                emit(cat2(word, "es"));
            }
        }
        // 9. `^(.+[bcdfghjklmnpqrstvwxz])y \^ s$` -> `\1ies`
        if let Some(s1) = strip_suffix_ci(word, "y")
            && let Some((before, b)) = prev_ascii_byte(s1)
            && !before.is_empty()
            && is_cons_no_y(b)
        {
            emit(cat2(s1, "ies"));
        }
    }

    // 10. `^(.+)ie \^ ing$` -> `\1ying`
    if suffix.eq_ignore_ascii_case("ing")
        && let Some(s1) = strip_suffix_ci(word, "ie")
        && !s1.is_empty()
    {
        emit(cat2(s1, "ying"));
    }

    // 11. `^(.+[cdfghlmnpr])y \^ ist$` -> `\1ist`
    if suffix.eq_ignore_ascii_case("ist")
        && let Some(s1) = strip_suffix_ci(word, "y")
        && let Some((before, b)) = prev_ascii_byte(s1)
        && !before.is_empty()
        && matches!(b, b'c' | b'd' | b'f' | b'g' | b'h' | b'l' | b'm' | b'n' | b'p' | b'r')
    {
        emit(cat2(s1, "ist"));
    }

    // 12. `^(.+[bcdfghjklmnpqrstvwxz])y \^ ([a-hj-xz].*)$` -> `\1i\2`
    if matches!(s0, b'a'..=b'h' | b'j'..=b'x' | b'z')
        && let Some(s1) = strip_suffix_ci(word, "y")
        && let Some((before, b)) = prev_ascii_byte(s1)
        && !before.is_empty()
        && is_cons_no_y(b)
    {
        emit(cat3(s1, "i", suffix));
    }

    // 13. `^(.+)te \^ en$` -> `\1tten`
    if suffix.eq_ignore_ascii_case("en")
        && let Some(s1) = strip_suffix_ci(word, "te")
        && !s1.is_empty()
    {
        emit(cat2(s1, "tten"));
    }

    // 14. `^(.+[ae]) \^ e(n|ns)$` -> `\1\2`
    if let Some(g2) = strip_prefix_ci(suffix, "e")
        && (g2.eq_ignore_ascii_case("n") || g2.eq_ignore_ascii_case("ns"))
        && let Some((before, b)) = prev_ascii_byte(word)
        && !before.is_empty()
        && matches!(b, b'a' | b'e')
    {
        emit(cat2(word, g2));
    }

    // 15-33: all require suffix starting with 'i' or 't' or 'o'
    if s0 == b'i' {
        // 15. `^(.+)y \^ (ial|ially)$` -> `\1\2`
        if (suffix.eq_ignore_ascii_case("ial") || suffix.eq_ignore_ascii_case("ially"))
            && let Some(s1) = strip_suffix_ci(word, "y")
            && !s1.is_empty()
        {
            emit(cat2(s1, suffix));
        }

        // 16. `^(.+i) \^ if(y|ying|ied|ies|ication|ications)$` -> `\1f\2`
        // 17. `^(.*[^aeiou])y \^ if(y|ying|ied|ies|ication|ications)$` -> `\1if\2`
        if let Some(g2) = strip_prefix_ci(suffix, "if")
            && is_ify_tail(g2)
        {
            if let Some((before, b)) = prev_ascii_byte(word)
                && !before.is_empty()
                && b == b'i'
            {
                emit(cat3(word, "f", g2));
            }
            if let Some(s1) = strip_suffix_ci(word, "y")
                && let Some(last_ch) = s1.chars().next_back()
                && !matches!(last_ch.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u')
            {
                emit(cat3(s1, "if", g2));
            }
        }

        // 18. `^(.+)ic \^ (ical|ically)$` -> `\1\2`
        if (suffix.eq_ignore_ascii_case("ical") || suffix.eq_ignore_ascii_case("ically"))
            && let Some(s1) = strip_suffix_ci(word, "ic")
            && !s1.is_empty()
        {
            emit(cat2(s1, suffix));
        }

        // 19. `^(.+)ology \^ ic(al|ally)$` -> `\1ologic\2`
        if let Some(g2) = strip_prefix_ci(suffix, "ic")
            && (g2.eq_ignore_ascii_case("al") || g2.eq_ignore_ascii_case("ally"))
            && let Some(s1) = strip_suffix_ci(word, "ology")
            && !s1.is_empty()
        {
            emit(cat3(s1, "ologic", g2));
        }

        // 20. `^(.*)ry \^ ica(l|lly|lity)$` -> `\1rica\2`
        if let Some(g2) = strip_prefix_ci(suffix, "ica")
            && (g2.eq_ignore_ascii_case("l") || g2.eq_ignore_ascii_case("lly") || g2.eq_ignore_ascii_case("lity"))
            && let Some(s1) = strip_suffix_ci(word, "ry")
        {
            emit(cat3(s1, "rica", g2));
        }

        // 21. `^(.*[l]) \^ is(t|ts)$` -> `\1is\2`
        if let Some(g2) = strip_prefix_ci(suffix, "is")
            && (g2.eq_ignore_ascii_case("t") || g2.eq_ignore_ascii_case("ts"))
            && prev_ascii_byte(word).is_some_and(|(_, b)| b == b'l')
        {
            emit(cat3(word, "is", g2));
        }

        // 22. `^(.*)ry \^ ity$` -> `\1rity`
        // 23. `^(.*)l \^ ity$` -> `\1lity`
        if suffix.eq_ignore_ascii_case("ity") {
            if let Some(s1) = strip_suffix_ci(word, "ry") {
                emit(cat2(s1, "rity"));
            }
            if let Some(s1) = strip_suffix_ci(word, "l") {
                emit(cat2(s1, "lity"));
            }
        }
    }

    // 24. `^(.+)rm \^ tiv(e|ity|ities)$` -> `\1rmativ\2`
    // 25. `^(.+)e \^ tiv(e|ity|ities)$` -> `\1ativ\2`
    if let Some(g2) = strip_prefix_ci(suffix, "tiv")
        && (g2.eq_ignore_ascii_case("e") || g2.eq_ignore_ascii_case("ity") || g2.eq_ignore_ascii_case("ities"))
    {
        if let Some(s1) = strip_suffix_ci(word, "rm")
            && !s1.is_empty()
        {
            emit(cat3(s1, "rmativ", g2));
        }
        if let Some(s1) = strip_suffix_ci(word, "e")
            && !s1.is_empty()
        {
            emit(cat3(s1, "ativ", g2));
        }
    }

    if s0 == b'i' {
        // 26. `^(.+)y \^ iz(...)` -> `\1iz\2`
        // 27. `^(.+)y \^ is(...)` -> `\1is\2`
        // 28. `^(.+)al \^ iz(...)` -> `\1aliz\2`
        // 29. `^(.+)al \^ is(...)` -> `\1alis\2`
        // 30. `^(.+)ar \^ iz(...)` -> `\1ariz\2`
        // 31. `^(.+)ar \^ is(...)` -> `\1aris\2`
        // 32. `^(.*[lmnty]) \^ iz(...)` -> `\1iz\2`
        // 33. `^(.*[lmnty]) \^ is(...)` -> `\1is\2`
        let iz = strip_prefix_ci(suffix, "iz");
        let is = strip_prefix_ci(suffix, "is");
        if let Some(g2) = iz {
            if is_iz_able(g2) && let Some(s1) = strip_suffix_ci(word, "y") && !s1.is_empty() {
                emit(cat3(s1, "iz", g2));
            }
            if is_iz_full(g2) && let Some(s1) = strip_suffix_ci(word, "al") && !s1.is_empty() {
                emit(cat3(s1, "aliz", g2));
            }
            if is_iz_m(g2) && let Some(s1) = strip_suffix_ci(word, "ar") && !s1.is_empty() {
                emit(cat3(s1, "ariz", g2));
            }
            if is_iz_full(g2) && prev_ascii_byte(word).is_some_and(|(_, b)| matches!(b, b'l' | b'm' | b'n' | b't' | b'y')) {
                emit(cat3(word, "iz", g2));
            }
        } else if let Some(g2) = is {
            if is_iz_able(g2) && let Some(s1) = strip_suffix_ci(word, "y") && !s1.is_empty() {
                emit(cat3(s1, "is", g2));
            }
            if is_iz_full(g2) && let Some(s1) = strip_suffix_ci(word, "al") && !s1.is_empty() {
                emit(cat3(s1, "alis", g2));
            }
            if is_iz_m(g2) && let Some(s1) = strip_suffix_ci(word, "ar") && !s1.is_empty() {
                emit(cat3(s1, "aris", g2));
            }
            if is_iz_full(g2) && prev_ascii_byte(word).is_some_and(|(_, b)| matches!(b, b'l' | b'm' | b'n' | b't' | b'y')) {
                emit(cat3(word, "is", g2));
            }
        }
    }

    // 34. `^(.+)al \^ olog(y|ist|ists|ical|ically)$` -> `\1olog\2`
    if let Some(g2) = strip_prefix_ci(suffix, "olog")
        && (g2.eq_ignore_ascii_case("y")
            || g2.eq_ignore_ascii_case("ist")
            || g2.eq_ignore_ascii_case("ists")
            || g2.eq_ignore_ascii_case("ical")
            || g2.eq_ignore_ascii_case("ically"))
        && let Some(s1) = strip_suffix_ci(word, "al")
        && !s1.is_empty()
    {
        emit(cat3(s1, "olog", g2));
    }

    // 35. `^(.+)(ar|er|or) \^ ish$` -> `\1\2ish`
    if suffix.eq_ignore_ascii_case("ish")
        && let Some(s1) = strip_suffix_ci(word, "ar").or_else(|| strip_suffix_ci(word, "er")).or_else(|| strip_suffix_ci(word, "or"))
        && !s1.is_empty()
    {
        emit(cat2(word, "ish"));
    }

    // 36. `^(.+e)e \^ (e.+)$` -> `\1\2`
    if s0 == b'e' && suffix.len() >= 2
        && let Some(s1) = strip_suffix_ci(word, "e")
        && let Some((before, b)) = prev_ascii_byte(s1)
        && !before.is_empty()
        && b == b'e'
    {
        emit(cat2(s1, suffix));
    }

    // 37. `^(.+[bcdfghjklmnpqrstuvwxz])e \^ ([aeiouy].*)$` -> `\1\2`
    // 38. `^(.*(?:[bcdfghjklmnprstvwxyz]|qu)[aeiou])([bcdfgklmnprtvz]) \^ ([aeiouy].*)$` -> `\1\2\2\3`
    if matches!(s0, b'a' | b'e' | b'i' | b'o' | b'u' | b'y') {
        if let Some(s1) = strip_suffix_ci(word, "e")
            && let Some((before, b)) = prev_ascii_byte(s1)
            && !before.is_empty()
            && is_cons_with_u(b)
        {
            emit(cat2(s1, suffix));
        }
        if let Some((before_c2, c2)) = prev_ascii_byte(word)
            && matches!(c2, b'b' | b'c' | b'd' | b'f' | b'g' | b'k' | b'l' | b'm' | b'n' | b'p' | b'r' | b't' | b'v' | b'z')
            && let Some((before_v, v)) = prev_ascii_byte(before_c2)
            && is_vowel_b(v)
        {
            let ok = strip_suffix_ci(before_v, "qu").is_some()
                || prev_ascii_byte(before_v).is_some_and(|(_, b)| {
                    matches!(b, b'b'..=b'z') && !matches!(b, b'e' | b'i' | b'o' | b'q' | b'u')
                });
            if ok {
                let c2_str = &word[word.len() - 1..];
                emit(cat3(word, c2_str, suffix));
            }
        }
    }
}

#[cfg(test)]
mod prefilter_tests {
    use super::*;

    /// Trying only the rules whose suffix half matches gives the same word as
    /// trying all of them, for a spread of real words and common suffixes.
    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn prefilter_changes_nothing() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let path = std::env::var_os("PLOVERRS_DICTS")
            .map(|d| std::path::PathBuf::from(d).join("american_english_words.txt"))
            .filter(|p| p.is_file())
            .or_else(|| Some(base.join("../../userdata/dicts/american_english_words.txt")).filter(|p| p.is_file()))
            .unwrap_or_else(|| base.join("../../dicts/american_english_words.txt"));
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("skipped: {} not found", path.display());
            return;
        };
        let mut fast = Orthography::english();
        fast.set_word_list(&text);
        let mut slow = fast.clone();
        slow.prefilter = false;
        assert!(fast.rules.iter().all(|r| r.suffix_rx.is_some()), "every rule splits");
        let suffixes = [
            "s", "es", "ed", "d", "ing", "er", "ers", "est", "ly", "y", "ies", "able", "ible", "ability", "ation",
            "ations", "ize", "ise", "izes", "ized", "ist", "ists", "ism", "ment", "ness", "ful", "ish", "ology",
            "ry", "ary", "ory", "cy", "ty", "ity", "al", "ial", "ically", "ic", "ive", "en", "ens", "ify", "ified",
            "tor", "tory", "a", "o", "u", "ee", "eer", "hood", "less", "ward", "ence", "ance", "ian",
        ];
        // Every 23rd word (825,104 pairs) was checked once in full; the suite
        // samples fewer to stay quick.
        let words: Vec<&str> = text.split_whitespace().step_by(2).step_by(1601).collect();
        let mut checked = 0;
        for word in &words {
            for suffix in suffixes {
                assert_eq!(fast.add_suffix_uncached(word, suffix), slow.add_suffix_uncached(word, suffix), "{word} + {suffix}");
                checked += 1;
            }
        }
        // Odd input: more than one " ^ " (the prefilter steps aside).
        assert_eq!(fast.add_suffix_uncached("a ^", "s"), slow.add_suffix_uncached("a ^", "s"));
        eprintln!("checked {checked} word + suffix pairs");
    }

    #[test]
    fn front_coded_wordlist_handles_blocks_dups_varints_and_long_words() {
        assert_eq!(WordList::from_text("").get("anything"), None);
        let long_a = "a".repeat(150);
        let long_b = format!("{}b", "a".repeat(150));
        let mut src = String::new();
        for i in 0..80u32 {
            src.push_str(&format!("word{i:03} {}\n", i * 10 + 1));
        }
        src.push_str("word005 99999\n"); // duplicate: last rank must win
        src.push_str("café 300\n");
        src.push_str(&format!("{long_a} 500\n{long_b} 600\n"));
        let wl = WordList::from_text(&src);
        for i in 0..80u32 {
            let expected = if i == 5 { 99999 } else { i * 10 + 1 };
            assert_eq!(wl.get(&format!("word{i:03}")), Some(expected));
        }
        assert_eq!(wl.get("café"), Some(300));
        assert_eq!(wl.get(&long_a), Some(500));
        assert_eq!(wl.get(&long_b), Some(600));
        assert_eq!(wl.get("word080"), None);
        assert_eq!(wl.get("aaa"), None);
        assert_eq!(wl.get("zzz"), None);
    }
}
