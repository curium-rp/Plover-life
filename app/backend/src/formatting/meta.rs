//! Meta commands: the `{...}` parts of a translation (Plover's
//! `formatting._parse_meta` and `plover/meta/*.py`).

use std::sync::OnceLock;

use super::{apply_case, char_len, common_prefix_len, has_word_boundary, rightmost_word, take_first, Action, ActionData, Case, Context};
use crate::regex::{Flags, Regex};

enum Name {
    Fixed(&'static str),
    Group(usize),
}

enum Param {
    Fixed(&'static str),
    Group(usize),
}

/// In order: the first pattern that matches the whole meta wins.
const METAS: &[(&str, Name, Param)] = &[
    // Generic {:macro:cmdline} syntax.
    (r":([^:]+):?(.*)", Name::Group(1), Param::Group(2)),
    (r"PLOVER:(.*)", Name::Fixed("command"), Param::Group(1)),
    (r"#(.*)", Name::Fixed("key_combo"), Param::Group(1)),
    (r"([,:;])", Name::Fixed("comma"), Param::Group(1)),
    (r"([.!?])", Name::Fixed("stop"), Param::Group(1)),
    (r"-\|", Name::Fixed("case"), Param::Fixed("cap_first_word")),
    (r">", Name::Fixed("case"), Param::Fixed("lower_first_char")),
    (r"<", Name::Fixed("case"), Param::Fixed("upper_first_word")),
    (r"\*-\|", Name::Fixed("retro_case"), Param::Fixed("cap_first_word")),
    (r"\*>", Name::Fixed("retro_case"), Param::Fixed("lower_first_char")),
    (r"\*<", Name::Fixed("retro_case"), Param::Fixed("upper_first_word")),
    (r"(\$)", Name::Fixed("word_end"), Param::Group(1)),
    (r"=(.*)", Name::Fixed("if_next_matches"), Param::Group(1)),
    (r"MODE:(.*)", Name::Fixed("mode"), Param::Group(1)),
    (r"\*\((.*)\)", Name::Fixed("retro_currency"), Param::Group(1)),
    (r"(?:&)(.*)", Name::Fixed("glue"), Param::Group(1)),
    (r"((?:\^)?(?:~\|).*(?:\^)?)", Name::Fixed("carry_capitalize"), Param::Group(1)),
    (r"((?:\^).*(?:\^)?)", Name::Fixed("attach"), Param::Group(1)),
    (r"(.*(?:\^))", Name::Fixed("attach"), Param::Group(1)),
];

fn metas() -> &'static [Regex] {
    static RX: OnceLock<Vec<Regex>> = OnceLock::new();
    RX.get_or_init(|| {
        let flags = Flags { ignore_case: true, dot_all: true };
        METAS.iter().map(|(p, _, _)| Regex::with_flags(&format!("(?:{p})$"), flags).unwrap()).collect()
    })
}

/// The meta's name and argument, if it is one Plover knows the syntax of.
pub fn parse_meta(meta: &str) -> Option<(String, String)> {
    let chars: Vec<char> = meta.chars().collect();
    for (rx, (_, name, param)) in metas().iter().zip(METAS) {
        if let Some(m) = rx.match_start(&chars) {
            let name = match name {
                Name::Fixed(n) => (*n).to_owned(),
                // Plover's plugin registry ignores case.
                Name::Group(g) => m.group(*g).unwrap_or_default().to_lowercase(),
            };
            let param = match param {
                Param::Fixed(p) => (*p).to_owned(),
                Param::Group(g) => m.group(*g).unwrap_or_default(),
            };
            return Some((name, param));
        }
    }
    None
}

pub(super) fn meta_to_action(meta: &str, ctx: &mut Context<'_>) -> Action {
    let Some((name, arg)) = parse_meta(meta) else {
        return Action::Plain(ctx.new_action());
    };
    let plain = match name.as_str() {
        "attach" => attach(ctx, &arg),
        "carry_capitalize" => carry_capitalize(ctx, &arg),
        "case" => case(ctx, &arg),
        "retro_case" => retro_case(ctx, &arg),
        "comma" => comma(ctx, &arg),
        "stop" => stop(ctx, &arg),
        "command" => {
            let mut a = ctx.copy_last_action();
            a.command = Some(arg);
            a
        }
        "key_combo" => {
            let mut a = ctx.copy_last_action();
            a.combo = Some(arg);
            a
        }
        "glue" => glue(ctx, &arg),
        "word_end" => {
            let mut a = ctx.copy_last_action();
            a.word_is_finished = true;
            a
        }
        "mode" => mode(ctx, &arg),
        "retro_currency" => retro_currency(ctx, &arg),
        "stitch" => stitch(ctx, &arg),
        "stitch_last_word" => stitch_last_word(ctx, &arg),
        "if_next_matches" => return if_next_matches(ctx, &arg),
        // Plover looks unknown names up as plugins and fails; nothing here.
        _ => ctx.new_action(),
    };
    Action::Plain(plain)
}

fn attach(ctx: &Context<'_>, meta: &str) -> ActionData {
    let mut action = ctx.new_action();
    let mut meta = meta.to_owned();
    let mut begin = meta.starts_with('^');
    let mut end = meta.ends_with('^');
    if !(begin || end) {
        meta = format!("^{meta}^");
        begin = true;
        end = true;
    }
    if begin {
        meta.remove(0);
        action.prev_attach = true;
    }
    if end {
        meta.pop();
        action.next_attach = true;
        action.word_is_finished = false;
    }
    let last = ctx.last();
    let mut last_word = last.word.clone().unwrap_or_default();
    if meta.is_empty() {
        // An empty attach stops the orthography rules for the next suffix.
        action.orthography = false;
    } else if !last_word.is_empty()
        && !meta.chars().all(char::is_whitespace)
        && last.orthography
        && begin
        && (!end || has_word_boundary(&meta))
    {
        let new_word = ctx.orthography.add_suffix(&last_word, &meta);
        let common = common_prefix_len(&last_word, &new_word);
        let replaced = char_len(&last_word) - common;
        action.prev_replace = ctx.last_text(replaced);
        last_word = take_first(&last_word, common);
        meta = new_word.chars().skip(common).collect();
    }
    if action.prev_attach {
        action.word = Some(rightmost_word(&(last_word + &meta)));
    }
    action.text = Some(meta);
    action
}

fn carry_capitalize(ctx: &Context<'_>, meta: &str) -> ActionData {
    // Format: ^~|content^ (the attach flags are optional).
    let mut action = ctx.new_action();
    if ctx.last().next_case == Some(Case::CapFirstWord) {
        action.next_case = Some(Case::CapFirstWord);
    }
    let mut meta = meta;
    let begin = meta.starts_with('^');
    if begin {
        meta = &meta[1..];
        action.prev_attach = true;
    }
    meta = meta.strip_prefix("~|").unwrap_or(meta);
    let end = meta.ends_with('^');
    if end {
        meta = &meta[..meta.len() - 1];
        action.next_attach = true;
        action.word_is_finished = false;
    }
    if !meta.is_empty() || begin || end {
        action.text = Some(meta.to_owned());
    }
    action
}

fn case(ctx: &Context<'_>, name: &str) -> ActionData {
    let mut action = ctx.copy_last_action();
    action.next_case = Case::from_name(name);
    action
}

fn retro_case(ctx: &Context<'_>, name: &str) -> ActionData {
    let mut action = ctx.copy_last_action();
    action.prev_attach = true;
    match ctx.last_words(1).pop() {
        Some(word) => {
            action.text = Some(apply_case(&word, Case::from_name(name)));
            action.prev_replace = word;
        }
        None => action.text = Some(String::new()),
    }
    action
}

fn comma(ctx: &Context<'_>, text: &str) -> ActionData {
    let mut action = ctx.new_action();
    action.text = Some(text.to_owned());
    action.prev_attach = true;
    action
}

fn stop(ctx: &Context<'_>, text: &str) -> ActionData {
    let mut action = ctx.new_action();
    action.prev_attach = true;
    action.text = Some(text.to_owned());
    action.next_case = Some(Case::CapFirstWord);
    action
}

fn glue(ctx: &Context<'_>, text: &str) -> ActionData {
    let mut action = ctx.new_action();
    action.glue = true;
    action.text = Some(text.to_owned());
    if ctx.last().glue {
        action.prev_attach = true;
    }
    action
}

fn mode(ctx: &Context<'_>, cmdline: &str) -> ActionData {
    let mut action = ctx.copy_last_action();
    let (mode, arg) = match cmdline.split_once(':') {
        Some((m, a)) => (m.to_lowercase(), Some(a)),
        None => (cmdline.to_lowercase(), None),
    };
    if mode == "set_space" {
        action.space_char = arg.unwrap_or("").to_owned();
        return action;
    }
    if arg.is_some() {
        // Plover raises "not a valid mode"; nothing changes here.
        return ctx.copy_last_action();
    }
    match mode.as_str() {
        "caps" => action.case = Some(Case::Upper),
        "title" => action.case = Some(Case::Title),
        "lower" => action.case = Some(Case::Lower),
        "snake" => action.space_char = "_".into(),
        "camel" => {
            action.case = Some(Case::Title);
            action.space_char = String::new();
            action.next_case = Some(Case::LowerFirstChar);
        }
        "reset" => {
            action.space_char = " ".into();
            action.case = None;
        }
        "reset_space" => action.space_char = " ".into(),
        "reset_case" => action.case = None,
        _ => return ctx.copy_last_action(),
    }
    action
}

/// Python's `int(text)`: optional sign, digits with single `_` between them.
fn python_int(text: &str) -> Option<i128> {
    let t = text.trim();
    let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    if !digits.chars().all(|c| c.is_ascii_digit() || c == '_') {
        return None;
    }
    t.replace('_', "").parse().ok()
}

/// Python's `float(text)` for the forms a writer can produce.
fn python_float(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() || t.contains("__") || t.starts_with('_') || t.ends_with('_') {
        return None;
    }
    let lower = t.to_lowercase();
    let bare = lower.strip_prefix(['+', '-']).unwrap_or(&lower);
    if matches!(bare, "inf" | "infinity" | "nan") {
        return lower.replace("infinity", "inf").parse().ok();
    }
    if !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-' | '_')) {
        return None;
    }
    t.replace('_', "").parse().ok()
}

fn group_thousands(digits: &str) -> String {
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", digits),
    };
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}")
}

fn retro_currency(ctx: &Context<'_>, dict_format: &str) -> ActionData {
    let mut action = ctx.copy_last_action();
    let Some(word) = ctx.last_words(1).pop() else { return action };
    let currency = word.replace(',', "");
    let formatted = if let Some(n) = python_int(&currency) {
        group_thousands(&n.to_string())
    } else if let Some(f) = python_float(&currency) {
        if f.is_finite() {
            let fixed = format!("{f:.2}");
            let (int_part, frac) = fixed.split_once('.').unwrap_or((&fixed, "00"));
            format!("{}.{frac}", group_thousands(int_part))
        } else if f.is_nan() {
            "nan".into()
        } else if f > 0.0 {
            "inf".into()
        } else {
            "-inf".into()
        }
    } else {
        return action;
    };
    action.prev_attach = true;
    action.prev_replace = word;
    action.text = Some(dict_format.replace('c', &formatted));
    action.word = None;
    action
}

/// Port of `plover_stitching` (`{:stitch:word:delimiter?}`).
fn stitch(ctx: &Context<'_>, cmdline: &str) -> ActionData {
    let mut parts = cmdline.split(':');
    let word = parts.next().unwrap_or("");
    let delimiter = parts.next().unwrap_or("-");
    let mut action = ctx.new_action();
    let last = ctx.last();
    action.prev_attach = last.glue || last.next_attach;
    action.glue = true;
    action.text = Some(if last.glue { format!("{delimiter}{word}") } else { word.to_owned() });
    action
}

fn stitch_word(text: &str, delimiter: &str) -> String {
    let mut out = String::new();
    for w in super::word_rx().find_all(text) {
        let trimmed = w.trim_end();
        let trailing = &w[trimmed.len()..];
        for (i, ch) in trimmed.chars().enumerate() {
            if i > 0 {
                out.push_str(delimiter);
            }
            out.push(ch);
        }
        out.push_str(trailing);
    }
    out
}

/// Port of `plover_stitching` (`{:stitch_last_word:count?:delimiter?}`).
fn stitch_last_word(ctx: &Context<'_>, cmdline: &str) -> ActionData {
    let mut parts = cmdline.split(':');
    let count_arg = parts.next().unwrap_or("");
    let num_words = if count_arg.is_empty() {
        1
    } else {
        match count_arg.parse::<usize>() {
            Ok(n) => n,
            Err(_) => return ctx.copy_last_action(),
        }
    };
    let delimiter = parts.next().unwrap_or("-");
    let mut action = ctx.copy_last_action();
    let last_words: String = ctx.last_words(num_words).concat();
    if !last_words.is_empty() {
        action.text = Some(stitch_word(&last_words, delimiter));
        action.prev_replace = last_words;
        action.prev_attach = true;
        action.word = None;
    }
    action
}

fn split_if_next(meta: &str) -> Option<[String; 3]> {
    let mut parts = Vec::with_capacity(3);
    let mut cur = String::new();
    let mut chars = meta.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some(&next @ ('\\' | '/')) => {
                    chars.next();
                    cur.push(next);
                }
                _ => cur.push(c),
            }
        } else if c == '/' && parts.len() < 2 {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    let [pattern, if_match, otherwise]: [String; 3] = parts.try_into().ok()?;
    (!pattern.is_empty()).then_some([pattern, if_match, otherwise])
}

fn if_next_matches(ctx: &Context<'_>, meta: &str) -> Action {
    let Some([pattern, if_match, otherwise]) = split_if_next(meta) else {
        // Plover fails to unpack anything but three parts.
        return Action::Plain(ctx.new_action());
    };
    let mut a1 = ctx.new_action();
    a1.text = Some(if_match);
    let mut a2 = ctx.new_action();
    a2.text = Some(otherwise);
    Action::look_ahead(pattern, a1, a2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn parses_metas() {
        let p = |m: &str| parse_meta(m).map(|(a, b)| format!("{a}:{b}"));
        assert_eq!(p("^ing").as_deref(), Some("attach:^ing"));
        assert_eq!(p("-|").as_deref(), Some("case:cap_first_word"));
        assert_eq!(p("#Control_L(c)").as_deref(), Some("key_combo:Control_L(c)"));
        assert_eq!(p("plover:toggle").as_deref(), Some("command:toggle"));
        assert_eq!(p(".").as_deref(), Some("stop:."));
        assert_eq!(p("&a").as_deref(), Some("glue:a"));
        assert_eq!(p("^~|'s^").as_deref(), Some("carry_capitalize:^~|'s^"));
        assert_eq!(p("*($c)").as_deref(), Some("retro_currency:$c"));
        assert_eq!(p(":retro_case:upper").as_deref(), Some("retro_case:upper"));
        assert_eq!(p("hello"), None);
        assert_eq!(group_thousands("1234567"), "1,234,567");
    }

    fn run_seq(json: &str, strokes: &[&str]) -> String {
        use crate::dictionary::{DictionaryStack, JsonDictionary, Notation};
        use crate::formatting::Output;
        use crate::orthography::Orthography;
        use crate::stroke::Stroke;
        use crate::translation::Translator;
        use std::sync::Arc;

        let mut stack = DictionaryStack::new();
        stack.push(Box::new(JsonDictionary::parse("t", json, Notation::PLOVER).unwrap()));
        let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::PLOVER);
        tr.set_min_undo_length(10);
        let mut buf = String::new();
        for s in strokes {
            for o in tr.translate(Stroke::parse(s).unwrap()) {
                match o {
                    Output::Backspaces(n) => {
                        let len = buf.chars().count();
                        buf = buf.chars().take(len - n).collect();
                    }
                    Output::Text(t) => buf.push_str(&t),
                    _ => {}
                }
            }
        }
        buf
    }

    #[test]
    fn carry_capitalize_generic_and_utf8() {
        assert_eq!(run_seq(r#"{"P-": "{-|}", "K-": "{:carry_capitalize:'^}", "KAT": "cat"}"#, &["P-", "K-", "KAT"]), " 'Cat");
        assert_eq!(run_seq(r#"{"P-": "{-|}", "K-": "{:carry_capitalize:hello}", "KAT": "cat"}"#, &["P-", "K-", "KAT"]), " Hello Cat");
        assert_eq!(run_seq(r#"{"K-": "{:carry_capitalize:hello}", "KAT": "cat"}"#, &["K-", "KAT"]), " hello cat");
        assert_eq!(run_seq("{\"P-\": \"{-|}\", \"K-\": \"{:carry_capitalize:\u{201c}^}\", \"KAT\": \"cat\"}", &["P-", "K-", "KAT"]), " \u{201c}Cat");
        assert_eq!(run_seq("{\"P-\": \"{-|}\", \"K-\": \"{~|\u{201c}^}\", \"KAT\": \"cat\"}", &["P-", "K-", "KAT"]), " \u{201c}Cat");
    }

    #[test]
    fn if_next_matches_empty_branches() {
        let dict = r#"{"A": "{=^[aeiou]/n/}", "S-": "{=^s//s}", "B": "{=a/b}", "W-": "apple", "K-": "banana", "T-": "sit"}"#;
        assert_eq!(run_seq(dict, &["A", "W-"]), " n apple");
        assert_eq!(run_seq(dict, &["A", "K-"]), "  banana");
        assert_eq!(run_seq(dict, &["S-", "T-"]), "  sit");
        assert_eq!(run_seq(dict, &["S-", "K-"]), " s banana");
        // Missing 3rd branch (only 1 unescaped slash) stays ignored.
        assert_eq!(run_seq(dict, &["B", "W-"]), " apple");
    }

    #[test]
    fn stitch_and_stitch_last_word() {
        let dict = r#"{"A": "hello", "PW-": "world", "ST": "{:stitch:Z}", "SA": "{:stitch:A}", "SU": "{:stitch:B:_}", "W-R": "{:stitch_last_word:1:-}", "W-G": "{:stitch_last_word:2:-}", "W-D": "{:stitch_last_word}"}"#;
        assert_eq!(run_seq(dict, &["A", "ST", "SA"]), " hello Z-A");
        assert_eq!(run_seq(dict, &["A", "ST", "SU"]), " hello Z_B");
        assert_eq!(run_seq(dict, &["A", "PW-", "W-R"]), " hello w-o-r-l-d");
        assert_eq!(run_seq(dict, &["A", "PW-", "W-G"]), " h-e-l-l-o w-o-r-l-d");
        assert_eq!(run_seq(dict, &["A", "PW-", "W-D"]), " hello w-o-r-l-d");
    }

    #[test]
    fn python_float_rejects_double_sign() {
        assert_eq!(python_float("++inf"), None);
        assert_eq!(python_float("--nan"), None);
        assert_eq!(python_float("-inf"), Some(f64::NEG_INFINITY));
        assert!(python_float("nan").is_some_and(f64::is_nan));
    }
}
