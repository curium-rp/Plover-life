//! The command line's grammar, for the shell and for the `:` line.

/// The options of one command, and its other words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub name: String,
    pub words: Vec<String>,
    pub limit: Option<usize>,
    /// Search: the theory to look in. A change: the theory it is meant for,
    /// refused if another is active by now.
    pub theory: Option<String>,
    /// `--in`: the dictionary.
    pub file: Option<String>,
    /// `--expected`: what the caller saw, so a newer change isn't overwritten.
    pub expected: Option<String>,
    /// `--advanced`: search finds every way to write the text.
    pub advanced: bool,
    /// `--dry`: only say what would happen (`dict cleanup`).
    pub dry_run: bool,
    /// `--group`: a sitting of the history, as `dict log` numbers them.
    pub group: Option<usize>,
}

const WITH_VALUE: [&str; 5] = ["--limit", "--theory", "--in", "--expected", "--group"];

impl Args {
    /// Options can be anywhere until `--`. They all start with `--`, so steno
    /// such as `-S` is always a word.
    pub fn parse(args: &[String]) -> Result<Args, String> {
        let mut parsed = Args::default();
        let mut rest = args.iter();
        parsed.name = rest.next().ok_or("Type a command. `help` lists them.")?.to_owned();
        let mut options = true;
        while let Some(arg) = rest.next() {
            if !options || !arg.starts_with("--") {
                parsed.words.push(arg.clone());
                continue;
            }
            if arg == "--" {
                options = false;
                continue;
            }
            if arg == "--advanced" {
                parsed.advanced = true;
                continue;
            }
            if arg == "--dry" {
                parsed.dry_run = true;
                continue;
            }
            let (option, value) = match arg.split_once('=') {
                Some((option, value)) if WITH_VALUE.contains(&option) => (option, Some(value.to_owned())),
                _ => (arg.as_str(), None),
            };
            if !WITH_VALUE.contains(&option) {
                return Err(format!("Unknown option {arg}. Put -- before text that starts with --."));
            }
            let value = match value {
                Some(value) => value,
                None => rest.next().cloned().ok_or_else(|| format!("{option} needs a value."))?,
            };
            match option {
                "--limit" => {
                    let limit = value.parse().ok().filter(|n| (1..=1000).contains(n));
                    parsed.limit = Some(limit.ok_or("--limit is a number from 1 to 1000.")?);
                }
                "--theory" => parsed.theory = Some(value),
                "--in" => parsed.file = Some(value),
                "--group" => parsed.group = Some(value.parse().map_err(|_| "--group is a sitting number: see `dict log`.")?),
                _ => parsed.expected = Some(value),
            }
        }
        Ok(parsed)
    }
}

/// Where a command's first plain word is: not its name, an option or an
/// option's value.
pub fn first_word_at(args: &[String]) -> Option<usize> {
    let mut rest = args.iter().enumerate().skip(1);
    while let Some((at, arg)) = rest.next() {
        if arg == "--" {
            return rest.next().map(|(at, _)| at);
        }
        if !arg.starts_with("--") {
            return Some(at);
        }
        if WITH_VALUE.contains(&arg.as_str()) {
            rest.next();
        }
    }
    None
}

/// Splits a typed line into arguments. Quotes hold spaces together. After
/// `add` and an outline, and after `change` and `set` and a name, the rest of
/// the line is text. The spaces around it are dropped (steno types them),
/// unless `--` came first: then it is exactly as typed. An option in that
/// text is refused, not saved as text: the shell would have read it as one.
pub fn split_line(line: &str) -> Result<Vec<String>, String> {
    let mut rest = line.trim_start();
    let mut out: Vec<String> = Vec::new();
    let (mut takes_text, mut value_next, mut options) = (false, false, true);
    while !rest.is_empty() {
        let (word, after) = next_word(rest);
        rest = after;
        if out.is_empty() {
            takes_text = matches!(word.as_str(), "add" | "change" | "set");
            out.push(word);
        } else if value_next {
            value_next = false;
            out.push(word);
        } else if options && word.starts_with("--") {
            value_next = WITH_VALUE.contains(&word.as_str());
            options = word != "--";
            out.push(word);
        } else if takes_text {
            // The first plain word: all that is left is its text.
            out.push(word);
            let text = after_one_space(rest).map(|text| if options { text.trim_matches([' ', '\t']) } else { text });
            if let Some(text) = text.filter(|t| !t.is_empty()) {
                if options {
                    if let Some(option) = option_in(text) {
                        let command = &out[0];
                        return Err(format!(
                            "{option} goes before the outline or name, as in `{command} {option} ...`. For that as text, start with `{command} --`. Nothing was changed."
                        ));
                    }
                    out.push("--".into());
                }
                out.push(text.to_owned());
            }
            return Ok(out);
        } else {
            out.push(word);
        }
        rest = rest.trim_start();
    }
    Ok(out)
}

fn option_in(text: &str) -> Option<&str> {
    text.split_whitespace()
        .map(|word| word.split('=').next().unwrap_or(word))
        .find(|word| *word == "--json" || WITH_VALUE.contains(word))
}

fn after_one_space(text: &str) -> Option<&str> {
    text.chars().next().map(|c| &text[c.len_utf8()..])
}

/// One word and what follows it. A lone quote is an ordinary character.
fn next_word(text: &str) -> (String, &str) {
    if let Some(inside) = text.strip_prefix('"')
        && let Some(end) = inside.find('"')
        && inside[end + 1..].chars().next().is_none_or(char::is_whitespace)
    {
        return (inside[..end].to_owned(), &inside[end + 1..]);
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (text[..end].to_owned(), &text[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Args {
        Args::parse(&split_line(line).unwrap()).unwrap()
    }

    #[test]
    fn lines() {
        assert_eq!(parse("search -S").words, ["-S"]);
        assert_eq!(parse("search of the --limit 5").words, ["of", "the"]);
        assert_eq!(parse("search of the --limit 5").limit, Some(5));
        assert_eq!(parse(r#"entries "my words.json" cat"#).words, ["my words.json", "cat"]);

        // The text is never read as options or quotes.
        assert_eq!(parse(r#"add TEFT say "hi"  --new"#).words, ["TEFT", r#"say "hi"  --new"#]);
        assert_eq!(parse("add -- TEFT say --in").words, ["TEFT", "say --in"]);
        let edit = parse(r#"add --in "my words.json" KAT  cat"#);
        assert_eq!((edit.file.as_deref(), edit.words), (Some("my words.json"), vec!["KAT".to_owned(), "cat".to_owned()]));
        assert_eq!(parse("change -- KAT -- dash").words, ["KAT", "-- dash"]);
        assert_eq!(parse("set serial_port").words, ["serial_port"]);
    }

    #[test]
    fn spaces_around_text() {
        assert_eq!(parse("add SKWRUPL  jump").words, ["SKWRUPL", "jump"]);
        assert_eq!(parse("set theme light \t").words, ["theme", "light"]);
        assert_eq!(parse("add -- SPAEUS  two ").words, ["SPAEUS", " two "]);
        // Not a space that a key types, so it is text.
        assert_eq!(parse("add TPHOB \u{a0}x\u{a0}").words, ["TPHOB", "\u{a0}x\u{a0}"]);
        assert_eq!(parse("add TEFT   ").words, ["TEFT"]);
    }

    #[test]
    fn the_first_plain_word() {
        let at = |line: &str| first_word_at(&split_line(line).unwrap());
        assert_eq!(at("include mine.json"), Some(1));
        assert_eq!(at("include --theory plover mine.json"), Some(3));
        assert_eq!(at("include --theory=plover mine.json"), Some(2));
        assert_eq!(at("include -- --mine.json"), Some(2));
        assert_eq!(at("include --theory plover"), None);
    }

    #[test]
    fn bad_options() {
        for line in ["search cat --limit 0", "search cat --nope", "search cat --theory"] {
            assert!(Args::parse(&split_line(line).unwrap()).is_err(), "{line}");
        }
    }

    #[test]
    fn options_after_the_text_are_refused() {
        for line in [
            "add PEUG piggy --in main.json",
            "add PEUG piggy --in=main.json",
            "change KAT kitten --theory plover",
            "set serial_port COM4 --expected COM3",
            "add TEFT test --json",
        ] {
            assert!(split_line(line).is_err(), "{line}");
        }
    }
}
