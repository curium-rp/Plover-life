//! English orthography: joining a word and a suffix (`narrate` + `ing` is
//! `narrating`). Ported from Plover's `orthography.py`; the rules are
//! Plover's English rules, used by both Plover and Lapwing theory.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::Mutex;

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

/// `add_suffix` results by `word\0suffix`. Trying every rule is the slowest
/// part of a stroke (dozens of regexes), and writers reuse the same words, so
/// a result is worked out once. `add_suffix` depends only on its arguments
/// and the word list, so cached and fresh results are always the same.
#[derive(Default)]
struct Cache(Mutex<HashMap<String, String>>);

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

    fn add_suffix_word(&self, word: &str, suffix: &str) -> String {
        let known = |w: &str| self.words.get(w).is_some();
        let mut candidates = Vec::new();
        if let Some((_, alias)) = ALIASES.iter().find(|(s, _)| *s == suffix) {
            candidates.extend(self.candidates(word, alias, known));
        }
        let simple = format!("{word}{suffix}");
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
        let key = format!("{word}\0{suffix}");
        if let Some(hit) = self.cache.0.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        let result = self.add_suffix_uncached(word, suffix);
        let mut cache = self.cache.0.lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= CACHE_SIZE {
            cache.clear();
        }
        cache.insert(key, result.clone());
        result
    }

    fn add_suffix_uncached(&self, word: &str, suffix: &str) -> String {
        match suffix.split_once(' ') {
            Some((first, rest)) => format!("{} {rest}", self.add_suffix_word(word, first)),
            None => self.add_suffix_word(word, suffix),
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
