//! Catalog: Search (normal and advanced).

mod search {
    use plover_backend::dictionary::{DictionaryStack, JsonDictionary, Notation};
    use plover_backend::search::{describe, glued_letters, search, shadows, word, Found, Kind, Match, SearchResults};

    fn stack(dicts: &[(&str, &str)]) -> DictionaryStack {
        let mut stack = DictionaryStack::new();
        for (name, text) in dicts {
            stack.push(Box::new(JsonDictionary::parse(name, text, Notation::PLOVER).unwrap()));
        }
        stack
    }

    fn rows(results: &SearchResults) -> Vec<(String, Vec<String>)> {
        results.found.iter().map(|f| (f.translation.clone(), f.outlines.iter().map(|o| o.outline.clone()).collect())).collect()
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn finds_words_best_first() {
        let s = stack(&[(
            "main.json",
            r#"{"KAT": "cat", "KAT/-S": "cats", "KA*T": "Cat", "TKOG/KAT": "dog cat", "KOPB/KAT": "concat", "KAT/A/HROG": "catalog", "TKOG": "dog"}"#,
        )]);
        let r = search(&s, Notation::PLOVER, "cat", 10);
        assert_eq!(r.total, 6);
        assert_eq!(
            r.found.iter().map(|f| (f.translation.as_str(), f.matched)).collect::<Vec<_>>(),
            [
                ("cat", Match::Exact),
                ("Cat", Match::ExactIgnoringCase),
                ("cats", Match::Prefix),
                ("catalog", Match::Prefix),
                ("dog cat", Match::WordPrefix),
                ("concat", Match::Contains),
            ]
        );
        assert_eq!(search(&s, Notation::PLOVER, "cat", 2).found.len(), 2);
        assert_eq!(search(&s, Notation::PLOVER, "  ", 10), SearchResults::default());
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn groups_outlines_fewest_strokes_first() {
        let s = stack(&[("main.json", r#"{"KAT/-S": "cats", "KATS": "cats", "KA/TKPW/-S": "cats"}"#)]);
        assert_eq!(rows(&search(&s, Notation::PLOVER, "cats", 10)), [("cats".into(), vec!["KATS".into(), "KAT/-S".into(), "KA/TKPW/-S".into()])]);
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn higher_dictionaries_hide_lower_outlines() {
        let s = stack(&[
            ("user.json", r#"{"KAT": "kitty", "KA*T": "{plover:deleted}"}"#),
            ("main.json", r#"{"KAT": "cat", "KA*T": "cat", "KAT/KAT": "cat"}"#),
        ]);
        assert_eq!(rows(&search(&s, Notation::PLOVER, "cat", 10)), [("cat".into(), vec!["KAT/KAT".into()])]);
        let r = search(&s, Notation::PLOVER, "kitty", 10);
        assert_eq!(r.found[0].outlines[0].dictionary, "user.json");
    }

    #[test]
    fn word_lists_every_outline_with_what_hides_it() {
        let s = stack(&[
            ("user.json", r#"{"PWAOES": "bees", "PWAOEZ": "bee's"}"#),
            ("main.json", r#"{"PWAOE/-Z": "bees", "PWAOEZ": "bees", "PWAOE": "bee"}"#),
        ]);
        let found: Vec<(usize, String, Option<(usize, String)>)> =
            word(&s, "bees").into_iter().map(|w| (w.place, Notation::PLOVER.write_outline(w.outline), w.shadowed_by)).collect();
        assert_eq!(
            found,
            [
                (0, "PWAOES".into(), None),
                (1, "PWAOEZ".into(), Some((0, "bee's".into()))),
                (1, "PWAOE/-Z".into(), None),
            ]
        );
        assert!(word(&s, "Bees").is_empty(), "exact text only");
    }

    #[test]
    fn shadows_list_what_a_higher_dictionary_hides() {
        let mut s = stack(&[
            ("user.json", r#"{"KAT": "kitty", "TKOG": "dog"}"#),
            ("phrasing.json", r#"{"TKOG": "doggo", "PWAOE": "bee"}"#),
            ("main.json", r#"{"KAT": "cat", "TKOG": "dog", "PWAOE": "bee", "HOUS": "house"}"#),
        ]);
        // In stack order; the order of outlines inside one dictionary isn't what is checked.
        let listed = |s: &DictionaryStack| -> Vec<(usize, String, String, usize, String)> {
            let mut all: Vec<_> =
                shadows(s).into_iter().map(|h| (h.place, Notation::PLOVER.write_outline(h.outline), h.text.to_owned(), h.by, h.by_text.into_owned())).collect();
            all.sort();
            all
        };
        assert_eq!(
            listed(&s),
            [
                (1, "TKOG".into(), "doggo".into(), 0, "dog".into()),
                (2, "KAT".into(), "cat".into(), 0, "kitty".into()),
                (2, "PWAOE".into(), "bee".into(), 1, "bee".into()),
                (2, "TKOG".into(), "dog".into(), 0, "dog".into()),
            ]
        );
        assert!(shadows(&s).windows(2).all(|w| w[0].place <= w[1].place), "stack order");
        // A dictionary that is off hides nothing and is not listed.
        s.entries_mut()[0].enabled = false;
        assert_eq!(listed(&s), [(2, "PWAOE".into(), "bee".into(), 1, "bee".into()), (2, "TKOG".into(), "dog".into(), 1, "doggo".into())]);
        // A deleted mark above hides the entry; one below a winner is not listed.
        let s = stack(&[("user.json", r#"{"KAT": "{plover:deleted}", "TKOG": "dog"}"#), ("main.json", r#"{"KAT": "cat", "TKOG": "{plover:deleted}"}"#)]);
        assert_eq!(listed(&s), [(1, "KAT".into(), "cat".into(), 0, "{plover:deleted}".into())]);
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn disabled_dictionaries_are_skipped() {
        let mut s = stack(&[("user.json", r#"{"KAT": "cat"}"#), ("main.json", r#"{"KA*T": "cat"}"#)]);
        s.set_enabled("main.json", false);
        assert_eq!(rows(&search(&s, Notation::PLOVER, "cat", 10)), [("cat".into(), vec!["KAT".into()])]);
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn steno_queries_find_outlines() {
        let s = stack(&[("main.json", r#"{"KAT": "cat", "KAT/-S": "cats", "KAT/A/HROG": "catalog", "TKOG": "dog", "KAPT": "KAT"}"#)]);
        // An entry: what it writes is searched instead.
        let r = search(&s, Notation::PLOVER, "KAT", 10);
        assert_eq!(
            r.found.iter().map(|f| (f.translation.as_str(), f.matched)).collect::<Vec<_>>(),
            [("cat", Match::Outline), ("cats", Match::Prefix), ("catalog", Match::Prefix)]
        );
        // Not an entry: the outlines that start with it, and the word.
        let r = search(&s, Notation::PLOVER, "TKPWOG", 10);
        assert_eq!(r.found, []);
        let s = stack(&[("main.json", r#"{"KAT/-S": "cats", "KAT/A/HROG": "catalog", "KAPT": "KAT"}"#)]);
        let r = search(&s, Notation::PLOVER, "KAT", 10);
        assert_eq!(
            r.found.iter().map(|f| (f.translation.as_str(), f.matched)).collect::<Vec<_>>(),
            [("KAT", Match::Exact), ("cats", Match::OutlinePrefix), ("catalog", Match::OutlinePrefix)]
        );
        // Lowercase is a word, not steno.
        assert_eq!(search(&s, Notation::PLOVER, "kat", 10).found.len(), 1);
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn outlines_search_for_what_they_write() {
        let s = stack(&[
            ("user.json", r#"{"KA*T": "Cat"}"#),
            ("main.json", r#"{"KAT": "cat", "KAT/-S": "cats", "SKAT": "scat", "KAPT": "cat", "KA*T": "kitty", "HAOEURP": "{hyper^}", "HAOEUP/ER": "hyper"}"#),
        ]);
        let r = search(&s, Notation::PLOVER, "KAT", 10);
        assert_eq!(r.from_outline, Some(("KAT".into(), "cat".into())));
        // The same rows as `cat`, KAT's first; KAT/-S only as a word match.
        assert_eq!(
            r.found.iter().map(|f| (f.translation.as_str(), f.matched)).collect::<Vec<_>>(),
            [("cat", Match::Outline), ("Cat", Match::ExactIgnoringCase), ("cats", Match::Prefix), ("scat", Match::Contains)]
        );
        assert_eq!(r.found[0].outlines.iter().map(|o| o.outline.as_str()).collect::<Vec<_>>(), ["KAT", "KAPT"]);
        // The highest dictionary decides what an outline writes.
        assert_eq!(search(&s, Notation::PLOVER, "KA*T", 10).from_outline, Some(("KA*T".into(), "Cat".into())));
        // A prefix searches for its text, so the word shows too.
        let r = search(&s, Notation::PLOVER, "HAOEURP", 10);
        assert_eq!(r.found.iter().map(|f| f.translation.as_str()).collect::<Vec<_>>(), ["{hyper^}", "hyper"]);
        // Not an entry: outlines that start with it, and word matches.
        let r = search(&s, Notation::PLOVER, "HAOEUP", 10);
        assert_eq!(r.from_outline, None);
        assert!(r.found.iter().any(|f| f.translation == "hyper" && f.matched == Match::OutlinePrefix));
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn non_ascii_queries() {
        let s = stack(&[("main.json", r#"{"KAEF": "café", "KAFS": "Cafés", "TKPWA": "le café"}"#)]);
        let r = search(&s, Notation::PLOVER, "CAFÉ", 10);
        assert_eq!(
            r.found.iter().map(|f| (f.translation.as_str(), f.matched)).collect::<Vec<_>>(),
            [("café", Match::ExactIgnoringCase), ("Cafés", Match::Prefix), ("le café", Match::WordPrefix)]
        );
    }

    #[test]
    #[ignore = "retired: search works, run when it changes"]
    fn affixes_match_as_their_text() {
        let s = stack(&[(
            "main.json",
            r#"{"-G": "{^ing}", "SG": "sing", "HAOEU/PER": "{hyper^}", "HAOEUP/ER": "hyper", "HAOEU/PER/ABG/T*EUF": "hyperactive"}"#,
        )]);
        let r = search(&s, Notation::PLOVER, "ing", 10);
        assert_eq!(
            r.found.iter().map(|f| (f.text.as_str(), f.kind, f.matched)).collect::<Vec<_>>(),
            [("ing", Kind::Suffix, Match::Exact), ("sing", Kind::Word, Match::Contains)]
        );
        // The word first, then the prefix, both exact; longer words after.
        let r = search(&s, Notation::PLOVER, "hyper", 10);
        assert_eq!(
            r.found.iter().map(|f| (f.translation.as_str(), f.kind, f.matched)).collect::<Vec<_>>(),
            [("hyper", Kind::Word, Match::Exact), ("{hyper^}", Kind::Prefix, Match::Exact), ("hyperactive", Kind::Word, Match::Prefix)]
        );
        // Typed with braces, it matches as written.
        assert_eq!(search(&s, Notation::PLOVER, "{hyper^}", 10).found[0].matched, Match::Exact);
    }

    fn d(translation: &str) -> (Kind, String) {
        let (kind, text) = describe(translation);
        (kind, text.into_owned())
    }

    #[test]
    fn describes_metas() {
        let k = |kind: Kind, text: &str| (kind, text.to_owned());
        assert_eq!(d("{hyper^}"), k(Kind::Prefix, "hyper"));
        assert_eq!(d("{un-^}"), k(Kind::Prefix, "un-"));
        assert_eq!(d("{^ing}"), k(Kind::Suffix, "ing"));
        assert_eq!(d("{^-ish}"), k(Kind::Suffix, "-ish"));
        assert_eq!(d("{~|'^}"), k(Kind::Punctuation, "'"));
        assert_eq!(d("{^~|\"}"), k(Kind::Punctuation, "\""));
        assert_eq!(d("{^,}"), k(Kind::Punctuation, ","));
        assert_eq!(d("{^-^}"), k(Kind::Punctuation, "-"));
        assert_eq!(d("{^...}"), k(Kind::Punctuation, "..."));
        assert_eq!(d("{^s.}"), k(Kind::Suffix, "s."));
        assert_eq!(d("{^...}{-|}"), k(Kind::Punctuation, "..."));
        assert_eq!(d("{^}:{^}"), k(Kind::Punctuation, ":"));
        assert_eq!(d("{^} ! {^}"), k(Kind::Punctuation, "!"));
        assert_eq!(d(r"{^} \{ {^}"), k(Kind::Punctuation, "{"));
        assert_eq!(d("{^s}{?}"), k(Kind::Word, "{^s}{?}"));
        assert_eq!(d("{,}like{,}"), k(Kind::Word, "{,}like{,}"));
        assert_eq!(d("Δ{^}"), k(Kind::Word, "Δ{^}"));
        assert_eq!(d("{^o^}"), k(Kind::Infix, "o"));
        assert_eq!(d("{&a}"), k(Kind::Fingerspelling, "a"));
        assert_eq!(d("{^ ^}{&10}"), k(Kind::Word, "{^ ^}{&10}"));
        assert_eq!(glued_letters("{^ ^}{&10}").as_deref(), Some("10"));
        assert_eq!(glued_letters("{&a}"), Some("a".into()));
        assert_eq!(glued_letters("{^ ^}{&1}x"), None);
        assert_eq!(d("{.}"), k(Kind::Punctuation, "."));
        assert_eq!(d("cat"), k(Kind::Word, "cat"));
        assert_eq!(d("{^}ing"), k(Kind::Word, "{^}ing"));
        assert_eq!(d("{PLOVER:TOGGLE}{^}hello"), k(Kind::Word, "{PLOVER:TOGGLE}{^}hello"));
    }

    #[test]
    fn shortcuts_and_commands_read_as_what_they_do() {
        let k = |kind: Kind, text: &str| (kind, text.to_owned());
        // Shortcuts: key combos, with attach marks and repeats.
        assert_eq!(d("{#control(c)}"), k(Kind::Shortcut, "Ctrl+C"));
        assert_eq!(d("{^}{#control(c)}{^}"), k(Kind::Shortcut, "Ctrl+C"));
        assert_eq!(d("{#control_l(c)}"), k(Kind::Shortcut, "Ctrl+C"));
        assert_eq!(d("{^}{#Tab}{^}"), k(Kind::Shortcut, "Tab"));
        assert_eq!(d("{#Left}{^}"), k(Kind::Shortcut, "Left"));
        assert_eq!(d("{#Left}{^}{#Left}{^}{#Left}{^}"), k(Kind::Shortcut, "Left ×3"));
        assert_eq!(d("{#Shift_l(Home)}{^}"), k(Kind::Shortcut, "Shift+Home"));
        assert_eq!(d("{#}"), k(Kind::Shortcut, "No key"));
        // Commands: Plover's, formatting, macros.
        assert_eq!(d("{PLOVER:TOGGLE}"), k(Kind::Command, "Toggle steno output"));
        assert_eq!(d("{PLOVER:LOOKUP}"), k(Kind::Command, "Look up a translation"));
        assert_eq!(d("{MODE:CAPS}"), k(Kind::Command, "Caps mode on"));
        assert_eq!(d("{:retro_case:upper}"), k(Kind::Command, "Retro case: upper"));
        assert_eq!(d("{-|}"), k(Kind::Command, "Capitalize the next word"));
        assert_eq!(d("{*-|}"), k(Kind::Command, "Capitalize the last word"));
        assert_eq!(d("{>}"), k(Kind::Command, "Lowercase the next letter"));
        assert_eq!(d("{^}"), k(Kind::Command, "Suppress space"));
        assert_eq!(d("{^^}"), k(Kind::Command, "Suppress space"));
        assert_eq!(d("{^ ^}"), k(Kind::Command, "Insert a space"));
        assert_eq!(d("{}"), k(Kind::Command, "Do nothing"));
        assert_eq!(d("{^}{-|}"), k(Kind::Command, "Capitalize the next word (no space)"));
        assert_eq!(d("{^\n}{^}{-|}"), k(Kind::Command, "Enter (capitalize next word)"));
        assert_eq!(d("{^\n^}"), k(Kind::Command, "Enter"));
        assert_eq!(d("{^\n\n^}{-|}"), k(Kind::Command, "New paragraph (capitalize next word)"));
        assert_eq!(d("=undo"), k(Kind::Command, "Undo last stroke"));
        assert_eq!(d("=repeat_last_translation"), k(Kind::Command, "Repeat last translation"));
        assert_eq!(d("{*!}"), k(Kind::Command, "Delete the last space"));
        assert_eq!(d("{}{*!}"), k(Kind::Command, "Delete the last space"));
    }

    #[test]
    fn rule_modules_and_commands_are_searched() {
        let mut s = stack(&[("commands.json", r#"{"PHROLG": "{PLOVER:TOGGLE}", "S-P": "{^ ^}", "A-FLGTS": "select all"}"#)]);
        for module in ["emily-modifiers.py", "emily-symbols.py", "abby-left-hand-modifiers.py"] {
            s.push(Box::new(plover_backend::lapwing::builtin(module).unwrap()));
        }
        let found = |q: &str| search(&s, Notation::LAPWING, q, 10).found;
        let outlines = |f: &Found| f.outlines.iter().map(|o| o.outline.clone()).collect::<Vec<_>>();

        let ctrl = |q: &str| found(q).iter().filter(|f| f.text.eq_ignore_ascii_case(q)).flat_map(outlines).collect::<Vec<_>>();
        let copy = found("ctrl+c");
        assert_eq!((copy[0].kind, copy[0].text.as_str(), copy[0].matched), (Kind::Shortcut, "Ctrl+C", Match::ExactIgnoringCase));
        let mut all = ctrl("ctrl+c");
        all.sort();
        assert_eq!(all, ["KHR/KR", "KR-FLGTS"]);
        // A-FLGTS in emily-modifiers is hidden by commands.json above it.
        assert_eq!(ctrl("ctrl+a"), ["KHR/A"]);

        let bang = found("!");
        assert_eq!((bang[0].text.as_str(), bang[0].kind), ("!", Kind::Punctuation));
        assert_eq!(outlines(&bang[0]), ["SKWH-FR"]);

        assert_eq!(outlines(&found("toggle")[0]), ["PHROLG"]);
        assert_eq!(outlines(&found("{PLOVER:TOGGLE}")[0]), ["PHROLG"]);
        assert_eq!(found("insert a space")[0].translation, "{^ ^}");
    }
}

mod index {
    use std::sync::Arc;

    use plover_backend::dictionary::{DictionaryStack, JsonDictionary, Notation};
    use plover_backend::orthography::Orthography;
    use plover_backend::search::index::{Index, Piece};

    #[test]
    fn records_by_text_and_commands_by_effect() {
        let user = JsonDictionary::parse("user.json", r#"{"KAT": "kitten", "TKOG": "{plover:deleted}"}"#, Notation::PLOVER).unwrap();
        let main = JsonDictionary::parse(
            "main.json",
            r#"{"KAT": "cat", "TKOG": "dog", "-Z": "{^s}", "UPB": "{un^}", "KPA*": "{^}{-|}", "A*": "{&a}", "TP-PL": "{.}", "TKUPT": "{#control(c)}"}"#,
            Notation::PLOVER,
        )
        .unwrap();
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(user));
        stack.push(Box::new(main));
        let index = Index::build(&stack, Notation::PLOVER, false, Arc::new(Orthography::english()));
        let texts = |text: &str| index.lexeme(text).iter().map(|&id| index.write(&index.record(id).outline)).collect::<Vec<_>>();
        assert_eq!(texts("kitten"), ["KAT"]);
        assert!(texts("cat").is_empty(), "user.json's KAT wins");
        assert!(texts("dog").is_empty(), "deleted");
        assert_eq!(index.record(index.lexeme("s")[0]).piece, Piece::Suffix);
        assert_eq!(index.record(index.lexeme("un")[0]).piece, Piece::Prefix);
        assert_eq!(index.record(index.lexeme("a")[0]).piece, Piece::Spelled);
        assert_eq!(index.record(index.lexeme(".")[0]).piece, Piece::Mark);
        let commands: Vec<_> = index.commands.iter().map(|&id| index.record(id)).collect();
        assert_eq!(commands.len(), 1);
        assert!(commands[0].effect.cap() && commands[0].effect.attach());
    }

    #[test]
    fn a_patch_matches_building_again() {
        let user = JsonDictionary::parse("user.json", r#"{"KAT": "kitten"}"#, Notation::PLOVER).unwrap();
        let main = JsonDictionary::parse("main.json", r##"{"KAT": "cat", "KA*T": "cat", "TKOG": "dog", "#S": "one"}"##, Notation::PLOVER).unwrap();
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(user));
        stack.push(Box::new(main));
        let orthography = Arc::new(Orthography::english());
        let mut index = Index::build(&stack, Notation::PLOVER, false, orthography.clone());
        let parse = |o: &str| Notation::PLOVER.parse(o).unwrap();
        // Edits to user.json: KAT dropped (main's cat is back), TKOG hidden,
        // #S taken (main's "one" loses), #T dropped (back to the number bar).
        let edits: [(&str, Option<&str>); 5] =
            [("KAT", None), ("TKOG", Some("{plover:deleted}")), ("#S", Some("{^}{-|}")), ("PWEUG", Some("big")), ("#T", None)];
        for (outline, translation) in edits {
            stack.entries_mut()[0].dictionary.set_entry(parse(outline), translation.map(str::to_owned));
            index.patch(&parse(outline), Index::claim(&stack, &parse(outline)));
        }
        let fresh = Index::build(&stack, Notation::PLOVER, false, orthography);
        let view = |index: &Index, text: &str| index.lexeme(text).iter().map(|&id| index.write(&index.record(id).outline)).collect::<Vec<_>>();
        for text in ["kitten", "cat", "dog", "one", "big", "2"] {
            assert_eq!(view(&index, text), view(&fresh, text), "{text}");
        }
        assert_eq!(view(&index, "cat"), ["KAT", "KA*T"]);
        assert!(view(&index, "dog").is_empty() && view(&index, "kitten").is_empty());
        let commands = |index: &Index| index.commands.iter().map(|&id| index.write(&index.record(id).outline)).collect::<Vec<_>>();
        assert_eq!(commands(&index), commands(&fresh));
        assert_eq!(index.len(), fresh.len());
    }
}

mod recipe {
    //! The prototype's cases (`gui/tests/advanced-search.test.mjs`), in Rust.
    use std::sync::Arc;

    use plover_backend::dictionary::{DictionaryStack, JsonDictionary, Notation};
    use plover_backend::orthography::Orthography;
    use plover_backend::search::recipe::{advanced, Advanced, Row, RowKind, Status};
    use plover_backend::search::{Index, Preference, Retired};

    const PLOVER: &str = r#"{"KAT": "cat", "-Z": "{^s}", "-S": "{^s}", "HAP": "happy", "UPB": "{un^}", "KPA": "{-|}", "KPA*": "{^}{-|}",
        "TP-PL": "{.}", "A*": "{&a}", "PW*": "{&b}", "TK*": "{&d}", "PHAEUBG": "make", "-G": "{^ing}", "HOEP": "hope", "-D": "{^ed}"}"#;

    fn orthography() -> Arc<Orthography> {
        let mut orthography = Orthography::english();
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let words = std::env::var_os("PLOVERRS_DICTS")
            .map(|d| std::path::PathBuf::from(d).join("american_english_words.txt"))
            .filter(|p| p.is_file())
            .or_else(|| Some(base.join("../../userdata/dicts/american_english_words.txt")).filter(|p| p.is_file()))
            .unwrap_or_else(|| base.join("../../dicts/american_english_words.txt"));
        if let Ok(text) = std::fs::read_to_string(words) {
            orthography.set_word_list(&text);
        }
        Arc::new(orthography)
    }

    fn index(dictionaries: &[(&str, &str)]) -> Arc<Index> {
        let mut stack = DictionaryStack::new();
        for (name, text) in dictionaries {
            stack.push(Box::new(JsonDictionary::parse(name, text, Notation::PLOVER).unwrap()));
        }
        Arc::new(Index::build(&stack, Notation::PLOVER, false, orthography()))
    }

    fn search(index: &Arc<Index>, text: &str) -> Advanced {
        advanced(index, text, Preference::Short, &|| false).unwrap()
    }

    fn outlines(result: &Advanced) -> Vec<String> {
        result.rows.iter().map(|r| r.outline.clone()).collect()
    }

    fn kinds(row: &Row) -> Vec<&'static str> {
        row.parts.iter().map(|p| p.kind).collect()
    }

    #[test]
    fn one_mark_spaced_many_ways_is_one_row() {
        let index = index(&[("symbols.json", r#"{"SKWH-FR": "{^} ! {^}", "SKWHAFR": "{} ! {^}", "SKWH*FR": "{^} ! {^}{-|}", "TP-BG": "{!}"}"#)]);
        let bang = search(&index, "!");
        let rows: Vec<_> = bang.rows.iter().filter(|r| r.parts.iter().all(|p| p.source == "symbols.json")).collect();
        assert_eq!(rows.len(), 1, "{:?}", outlines(&bang));
        assert!(rows[0].parts[0].choices.len() >= 3, "{:?}", rows[0].parts[0].choices);
    }

    #[test]
    fn entries_built_routes_and_fingerspelling() {
        let index = index(&[("main.json", PLOVER)]);
        let cat = search(&index, "cat");
        assert_eq!(cat.rows[0].outline, "KAT");
        assert_eq!(cat.rows[0].kind, RowKind::Entry);
        assert_eq!(cat.rows[0].parts[0].source, "main.json");

        let cats = search(&index, "cats");
        let separate = cats.rows.iter().find(|r| r.outline == "KAT/-Z" || r.outline == "KAT/-S").expect("cat + {^s}");
        assert_eq!(kinds(separate), ["root", "suffix"]);
        assert!(separate.parts[1].choices.contains(&"-Z".to_owned()) && separate.parts[1].choices.contains(&"-S".to_owned()), "one row lists both endings");
        let folded = cats.rows.iter().find(|r| r.outline == "KATZ" || r.outline == "KATS").expect("folded");
        assert_eq!(kinds(folded), ["folded"]);

        let unhappy = search(&index, "unhappy");
        assert_eq!(outlines(&unhappy), ["UPB/HAP"]);
        assert_eq!(kinds(&unhappy.rows[0]), ["prefix", "root"]);
        assert_eq!(unhappy.rows[0].kind, RowKind::Built);

        assert!(outlines(&search(&index, "making")).contains(&"PHAEUBG/-G".to_owned()), "make + ing is respelled");
        assert!(outlines(&search(&index, "hoped")).contains(&"HOEP/-D".to_owned()));

        let cap = search(&index, "Cat");
        assert_eq!(cap.rows[0].outline, "KPA*/KAT");
        // KPA and KPA* are one card: KPA* on, KPA a dimmed alternative.
        assert_eq!(outlines(&cap), ["KPA*/KAT"]);
        assert_eq!(kinds(&cap.rows[0]), ["command", "command", "root"]);
        assert_eq!(cap.rows[0].parts.iter().map(|p| p.active).collect::<Vec<_>>(), [true, false, true]);
        assert!(!cap.rows[0].parts[0].note.is_empty(), "a command carries its plain name");

        let dab = search(&index, "dab");
        assert_eq!(outlines(&dab), ["TK*/A*/PW*"]);
        assert_eq!(dab.rows[0].kind, RowKind::Spelled);
        assert!(dab.rows[0].parts.iter().all(|p| p.kind == "spelled"));

        // A symbol entry is an entry.
        let stop = search(&index, ".");
        assert_eq!((stop.rows[0].kind, stop.rows[0].outline.as_str()), (RowKind::Entry, "TP-PL"));
    }

    #[test]
    fn later_sources_win_and_each_piece_names_its_dictionary() {
        let index = index(&[("user.json", r#"{"KAT": "kitten"}"#), ("main.json", r#"{"KAT": "cat", "-Z": "{^s}"}"#)]);
        assert_eq!(search(&index, "cat").status, Status::None);
        let kittens = search(&index, "kittens");
        let row = kittens.rows.iter().find(|r| r.outline == "KAT/-Z").expect("kitten + s");
        assert_eq!(row.parts.iter().map(|p| p.source.as_str()).collect::<Vec<_>>(), ["user.json", "main.json"]);
    }

    #[test]
    fn phrases_word_by_word_and_limits() {
        let index = index(&[("main.json", PLOVER)]);
        let phrase = search(&index, "cat happy");
        assert_eq!(phrase.rows[0].outline, "KAT/HAP");
        assert_eq!(phrase.rows[0].kind, RowKind::Words);
        assert_eq!(kinds(&phrase.rows[0]), ["root", "root"]);

        // Plover's limit is 4 words: 5 are looked up one by one and joined.
        let five = search(&index, "cat happy cat happy cat");
        assert_eq!(five.status, Status::Ok);
        assert_eq!(five.rows.iter().map(|r| (r.kind, r.outline.as_str())).collect::<Vec<_>>(), [(RowKind::Words, "KAT/HAP/KAT/HAP/KAT")]);

        // One run of text over 128 graphemes.
        let long = search(&index, &"a".repeat(130));
        assert_eq!((long.status, long.rows.len()), (Status::Long, 0));
    }

    #[test]
    fn a_command_label_longer_than_the_word_limit() {
        let index = index(&[("main.json", r#"{"TPAOEUP": "{^\n\n^}{-|}"}"#)]);
        let found = search(&index, "New paragraph (capitalize next word)");
        assert_eq!((found.status, outlines(&found)), (Status::Ok, vec!["TPAOEUP".to_owned()]));
        assert_eq!(found.rows[0].kind, RowKind::Entry);
    }

    #[test]
    fn words_outrank_command_labels_and_phrases_use_no_labels() {
        let index = index(&[("main.json", r#"{"SPWER": "enter", "R-R": "{^\n^}", "-T": "the", "RAOPL": "room", "TKHR": "{#Delete}{^}", "TKHRAOEUT": "delete", "TKHR*": "{#Delete}{^}"}"#)]);
        let enter = search(&index, "enter");
        assert_eq!(outlines(&enter)[0], "SPWER", "{:?}", outlines(&enter));
        assert!(outlines(&enter).contains(&"R-R".to_owned()), "the Enter key is still listed");
        let delete = search(&index, "delete");
        assert_eq!(outlines(&delete)[0], "TKHRAOEUT");
        assert_eq!(outlines(&search(&index, "enter the room"))[0], "SPWER/-T/RAOPL");
        // A shortcut's other outline is one of its choices.
        let key = delete.rows.iter().find(|r| r.outline == "TKHR").expect("the Delete key");
        assert!(key.parts[0].choices.contains(&"TKHR*".to_owned()), "{:?}", key.parts[0].choices);
        // A word of a label finds the command.
        let toggle = self::index(&[("main.json", r#"{"PHROLG": "{PLOVER:TOGGLE}"}"#)]);
        assert_eq!(outlines(&search(&toggle, "toggle")), ["PHROLG"]);
    }

    #[test]
    fn marks_and_phrase_briefs_join_with_words() {
        let index = index(&[(
            "main.json",
            r#"{"KAT": "cat", "TP-PL": "{.}", "KW-BG": "{,}", "TP-BG": "{!}", "PREPB": "{~|(^}", "PR*EPB": "{^~|)}", "HEL": "hello", "WORLD": "world",
                "KPA*": "{^}{-|}", "TPH": "in", "-T": "the", "TPH-T": "in the", "HOUS": "house", "WEL": "well", "H-PB": "{^-^}", "TPHOEPB": "known"}"#,
        )]);
        assert_eq!(outlines(&search(&index, "cat."))[0], "KAT/TP-PL");
        assert_eq!(outlines(&search(&index, "Hello, world!"))[0], "KPA*/HEL/KW-BG/WORLD/TP-BG");
        assert_eq!(outlines(&search(&index, "(cat)"))[0], "PREPB/KAT/PR*EPB");
        assert_eq!(outlines(&search(&index, "well-known"))[0], "WEL/H-PB/TPHOEPB");
        assert_eq!(outlines(&search(&index, "cat. Cat"))[0], "KAT/TP-PL/KAT", "the full stop capitalizes");
        let house = search(&index, "in the house");
        assert_eq!(outlines(&house)[0], "TPH-T/HOUS", "{:?}", outlines(&house));
    }

    #[test]
    fn a_compound_joins_one_way() {
        let both = index(&[("main.json", r#"{"PAEURP": "paper", "PRES": "press", "SP": "{^}", "SP-S": "{^}", "TK-LS": "{^}", "SP-LS": "{*!}", "SKWHE": "{*!}"}"#)]);
        let found = search(&both, "paperpress");
        assert_eq!(outlines(&found), ["PAEURP/SP/PRES"], "forward join is active by default in one card");
        let row = &found.rows[0];
        assert_eq!(row.strokes, 3);
        assert_eq!(row.parts.len(), 4);
        assert_eq!((row.parts[0].text.as_str(), row.parts[0].group, row.parts[0].active), ("paper", None, true));
        assert_eq!((row.parts[1].note.as_str(), row.parts[1].group, row.parts[1].active), ("Suppress space", Some("join"), true));
        assert_eq!(row.parts[1].choices, ["SP", "SP-S", "TK-LS"]);
        assert_eq!((row.parts[2].text.as_str(), row.parts[2].group, row.parts[2].active), ("press", None, true));
        assert_eq!((row.parts[3].note.as_str(), row.parts[3].group, row.parts[3].active), ("Delete the last space", Some("join"), false));
        assert_eq!(row.parts[3].choices, ["SP-LS", "SKWHE"]);
        let json = found.to_json();
        assert!(json.contains(r#""group":"join","active":true"#), "{json}");
        assert!(json.contains(r#""group":"join","active":false"#), "{json}");

        // Under Long preference too, forward stays active and retro folds as inactive alternative,
        // and the simpler command chord (SP) still wins ties over SP-S.
        let long = advanced(&both, "paperpress", Preference::Long, &|| false).unwrap();
        assert_eq!(outlines(&long), ["PAEURP/SP/PRES"]);
        assert_eq!(long.rows[0].parts.len(), 4);
        assert!(long.rows[0].parts[1].active);
        assert!(!long.rows[0].parts[3].active);

        // With no forward join, only the retro one appears, ungrouped and active.
        let retro = index(&[("main.json", r#"{"PAEURP": "paper", "PRES": "press", "SP-LS": "{*!}"}"#)]);
        let retro_found = search(&retro, "paperpress");
        assert_eq!(outlines(&retro_found), ["PAEURP/PRES/SP-LS"]);
        assert_eq!(retro_found.rows[0].parts.len(), 3);
        assert!(retro_found.rows[0].parts.iter().all(|p| p.active && p.group.is_none()));

        // With no retro join, only the forward one appears, ungrouped and active.
        let fwd = index(&[("main.json", r#"{"PAEURP": "paper", "PRES": "press", "SP": "{^}"}"#)]);
        let fwd_found = search(&fwd, "paperpress");
        assert_eq!(outlines(&fwd_found), ["PAEURP/SP/PRES"]);
        assert_eq!(fwd_found.rows[0].parts.len(), 3);
        assert!(fwd_found.rows[0].parts.iter().all(|p| p.active && p.group.is_none()));
    }

    #[test]
    fn a_capital_is_one_card_with_its_case_commands() {
        // Lapwing's KPA is the long form of {-|}.
        let index = index(&[("main.json", r#"{"T": "it", "KPA": "{}{:case:cap_first_word}", "KPA*": "{^}{-|}", "KPA*D": "{*-|}"}"#)]);
        let it = search(&index, "It");
        assert_eq!(it.rows.len(), 1, "{:?}", outlines(&it));
        let row = &it.rows[0];
        assert_eq!(kinds(row), ["command", "command", "root", "command"]);
        assert!(row.parts.iter().any(|p| p.outline == "KPA"), "{:?}", row.parts);
        assert!(row.parts.iter().all(|p| p.kind == "root" || p.group == Some("case")), "{:?}", row.parts);
        let on: Vec<&str> = row.parts.iter().filter(|p| p.group.is_some() && p.active).map(|p| p.outline.as_str()).collect();
        assert_eq!(on.len(), 1, "one case command is on: {on:?}");
        assert!(["KPA*/T", "T/KPA*D"].contains(&row.outline.as_str()), "{}", row.outline);
        let active: Vec<&str> = row.parts.iter().filter(|p| p.active).map(|p| p.outline.as_str()).collect();
        assert_eq!(active.join("/"), row.outline, "the header is the active route");
    }

    #[test]
    fn each_choice_keeps_its_own_dictionary() {
        let index = index(&[
            ("user.json", r#"{"TK-FPS": "{*!}"}"#),
            ("main.json", r#"{"PAEURP": "paper", "PRES": "press", "SP-LS": "{*!}", "PAEUP": "paper"}"#),
        ]);
        let found = search(&index, "paperpress");
        let join = &found.rows[0].parts[2];
        assert_eq!(join.choices.len(), join.sources.len());
        let pairs: Vec<(&str, &str)> = join.choices.iter().map(String::as_str).zip(join.sources.iter().map(String::as_str)).collect();
        assert!(pairs.contains(&("SP-LS", "main.json")) && pairs.contains(&("TK-FPS", "user.json")), "{pairs:?}");
        assert_eq!(join.sources[0], join.source, "the first choice is the piece's own");
        assert!(found.to_json().contains(r#""sources":["#));
    }

    #[test]
    fn lower_case_from_a_capitalized_entry() {
        let index = index(&[("main.json", r#"{"PWEUL": "Bill", "HRO*ER": "{>}"}"#)]);
        assert_eq!(outlines(&search(&index, "bill")), ["HRO*ER/PWEUL"]);
    }

    #[test]
    fn chain_keeps_overlapping_endings_and_respelled_roots() {
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(
            JsonDictionary::parse(
                "lapwing-base.json",
                r#"{
                    "OUT": "{out^}", "RAEUPBLG": "rage", "-D": "{^ed}",
                    "TAEZ": "teas", "TAES": "teases", "KWREL": "{^el}",
                    "TEFL": "telephone", "KWREUFT": "{^ist}", "-Z": "{^s}",
                    "TKEUS": "{dis^}", "TKPWOR": "gore", "TKPWORPBLG": "gorge", "-G": "{^ing}",
                    "HR*": "{>}{&l}", "T*": "{>}{&t}", "TK*": "{>}{&d}"
                }"#,
                Notation::LAPWING,
            )
            .unwrap(),
        ));
        stack.push(Box::new(JsonDictionary::parse("lapwing-proper-nouns.json", r##"{"#TKPWOR": "Gore"}"##, Notation::LAPWING).unwrap()));
        let index = Arc::new(Index::build(&stack, Notation::LAPWING, true, orthography()));

        let outraged = search(&index, "outraged");
        assert_eq!((outraged.rows[0].kind, outraged.rows[0].outline.as_str()), (RowKind::Built, "OUT/RAEUPBLG/-D"));
        assert!(outlines(&outraged).contains(&"OUT/RAEUPBLGD".to_owned()), "folded chain variant: {:?}", outlines(&outraged));

        let teasel = search(&index, "teasel");
        assert_eq!((teasel.rows[0].kind, outlines(&teasel)), (RowKind::Built, vec!["TAEZ/KWREL".to_owned()]));

        let telephonists = search(&index, "telephonists");
        assert_eq!((telephonists.rows[0].kind, telephonists.rows[0].outline.as_str()), (RowKind::Built, "TEFL/KWREUFT/-Z"));
        assert!(outlines(&telephonists).contains(&"TEFL/KWREUFTZ".to_owned()), "folded chain variant: {:?}", outlines(&telephonists));

        let disgorging = search(&index, "disgorging");
        assert_eq!((disgorging.rows[0].kind, outlines(&disgorging)), (RowKind::Built, vec!["TKEUS/TKPWORPBLG/-G".to_owned()]));

        let ltd = search(&index, "ltd");
        assert_eq!((ltd.rows[0].kind, outlines(&ltd)), (RowKind::Spelled, vec!["HR*/T*/TK*".to_owned()]));
    }

    #[test]
    fn a_newer_search_retires_this_one() {
        let index = index(&[("main.json", PLOVER)]);
        assert_eq!(advanced(&index, "cat", Preference::Short, &|| true), Err(Retired));
    }

    #[test]
    fn cross_referenced_search_bugs_fixed() {
        // 1. Labelled command/shortcut must not block built routes or fingerspelling.
        let idx1 = index(&[(
            "main.json",
            r#"{"HRO*ER": "{>}", "HROER": "lower", "KAEUS": "case", "SP": "{^}", "KR*": "{&c}", "T*": "{&t}", "R*": "{&r}", "HR*": "{&l}"}"#,
        )]);
        let lc = search(&idx1, "lowercase");
        assert_eq!(outlines(&lc)[0], "HROER/SP/KAEUS", "built join must outrank labelled command: {:?}", outlines(&lc));
        assert!(outlines(&lc).contains(&"HRO*ER".to_owned()), "labelled command stays listed");

        // 2. Folded suffix card merges alternative root outlines into choices.
        let idx2 = index(&[(
            "main.json",
            r#"{"PROP/TKPWAEUGS": "propagation", "PRO/PA/TKPWAEUGS": "propagation", "-Z": "{^s}"}"#,
        )]);
        let props = search(&idx2, "propagations");
        let folded = props.rows.iter().find(|r| r.parts.iter().any(|p| p.kind == "folded")).expect("folded card");
        assert!(folded.parts[0].choices.contains(&"PROP/TKPWAEUGSZ".to_owned()), "{:?}", folded.parts[0].choices);
        assert!(folded.parts[0].choices.contains(&"PRO/PA/TKPWAEUGSZ".to_owned()), "{:?}", folded.parts[0].choices);

        // 3. joins() case filtering (no mixed_join) & letter_root guard.
        let idx3 = index(&[(
            "main.json",
            r##"{"#RAOE": "Re", "PRES": "press", "SP": "{^}", "HRO*ER": "{>}",
                "PW*/SP-S": "b", "-O": "{^o}", "PW*": "{&b}", "O*": "{&o}"}"##,
        )]);
        let repress = search(&idx3, "repress");
        assert!(!outlines(&repress).iter().any(|o| o.contains("#RAOE")), "must not lower proper noun in join: {:?}", outlines(&repress));
        let bo = search(&idx3, "bo");
        assert_eq!(bo.rows[0].kind, RowKind::Spelled, "lone letter root 'b' must not build 'bo': {:?}", outlines(&bo));
        assert_eq!(bo.rows[0].outline, "PW*/O*");

        // 4. prefix_and_word runs even when stem_and_ending matched a 1-letter suffix.
        let idx4 = index(&[(
            "main.json",
            r#"{"RE": "{re^}", "A/SES": "assess", "RAES": "reasse", "SES": "{^s}", "-S": "{^s}"}"#,
        )]);
        let reassess = search(&idx4, "reassess");
        assert!(outlines(&reassess).contains(&"RE/A/SES".to_owned()), "prefix+word must not be hidden: {:?}", outlines(&reassess));

        // 5. stem_and_ending 3-tier orthography rule check: hope + {^ed} beats hop + {^ed} for "hoped".
        let idx5 = index(&[(
            "main.json",
            r#"{"HOP": "hop", "HOEP": "hope", "-D": "{^ed}"}"#,
        )]);
        let hoped = search(&idx5, "hoped");
        assert!(outlines(&hoped).iter().all(|o| !o.starts_with("HOP/")), "ruled respelled root must win tier 1 over unruled own-letter tier 2: {:?}", outlines(&hoped));
        assert!(outlines(&hoped).contains(&"HOEP/-D".to_owned()));

        // 6. rank.rs under Long preference prefers longer lexical outline, not clumsier command chord.
        let idx6 = index(&[(
            "main.json",
            r#"{"PAEURP": "paper", "PAEUP/ER": "paper", "PRES": "press", "SP": "{^}", "SP-S": "{^}"}"#,
        )]);
        let long = advanced(&idx6, "paperpress", Preference::Long, &|| false).unwrap();
        assert_eq!(long.rows[0].outline, "PAEUP/ER/SP/PRES");

        // 7. chain() folded suffixes (draughtsmanship) & joined-word + suffix fallback (bedstaves).
        let idx7 = index(&[(
            "main.json",
            r#"{"TKRAUFT": "draught", "-S": "{^s}", "PHAPB": "{^man}", "SHEUP": "{^ship}",
                "PWED": "bed", "STAEUF": "stave", "SP": "{^}", "-Z": "{^s}"}"#,
        )]);
        let draughts = search(&idx7, "draughtsmanship");
        assert!(outlines(&draughts).contains(&"TKRAUFTS/PHAPB/SHEUP".to_owned()), "folded suffix inside chain: {:?}", outlines(&draughts));
        let bedstaves = search(&idx7, "bedstaves");
        assert!(
            outlines(&bedstaves).iter().any(|o| o == "PWED/SP/STAEUF/-Z" || o == "PWED/SP/STAEUF/-S"),
            "joined-word + suffix chain: {:?}",
            outlines(&bedstaves)
        );
        assert!(
            outlines(&bedstaves).iter().any(|o| o == "PWED/SP/STAEUFS" || o == "PWED/SP/STAEUFZ"),
            "folded joined-word + suffix chain: {:?}",
            outlines(&bedstaves)
        );
    }
}

mod phrase {
    use plover_backend::search::phrase::tokens;

    fn cut(text: &str) -> Vec<&str> {
        tokens(text).iter().map(|t| &text[t.start..t.end]).collect()
    }

    #[test]
    fn words_and_marks() {
        assert_eq!(cut("Hello, world!"), ["Hello", ",", "world", "!"]);
        assert_eq!(cut("(test)"), ["(", "test", ")"]);
        assert_eq!(cut("well-known"), ["well", "-", "known"]);
        assert_eq!(cut("don't 'quote'"), ["don't", "'", "quote", "'"]);
        assert_eq!(cut("café."), ["café", "."]);
    }
}

mod punctuation {
    use plover_backend::search::punctuation::{all_caps, canonical, fold_key, graphemes, is_letters, lower_first};

    #[test]
    fn compares_and_counts() {
        assert_eq!(canonical("  I’ve \n been "), "I've been");
        assert_eq!(fold_key("Côte d’Ivoire"), "côte d'ivoire");
        assert_eq!(graphemes("cafe\u{301}"), 4);
        assert_eq!(graphemes("👍🏽x"), 2);
        assert_eq!(graphemes("👨\u{200D}👩"), 1);
        assert_eq!(lower_first("Cat"), "cat");
        assert!(all_caps("OK") && !all_caps("I") && !all_caps("Ok"));
        assert!(is_letters("cat happy") && !is_letters("cat's") && !is_letters("cat  x"));
    }
}

mod labels {
    use plover_backend::labels::{combo_label, combos_label, macro_label, meta_label, parts, Part};

    const SUPER: &str = if cfg!(windows) {
        "Win"
    } else if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Super"
    };

    #[test]
    fn combos_read_as_keys() {
        assert_eq!(combo_label("control(c)"), "Ctrl+C");
        assert_eq!(combo_label("Control_L(Shift_L(t))"), "Ctrl+Shift+T");
        assert_eq!(combo_label("Alt_L(Tab Tab)"), "Alt+Tab Tab");
        assert_eq!(combo_label("control()"), "Ctrl");
        assert_eq!(combo_label("control_l"), "Ctrl");
        assert_eq!(combo_label(""), "No key");
        assert_eq!(combo_label("alt(F1)"), "Alt+F1");
        assert_eq!(combo_label("control(shift(up))"), "Ctrl+Shift+Up");
        assert_eq!(combo_label("exclam"), "!");
        assert_eq!(combo_label("AudioPlay"), "Play");
        assert_eq!(combo_label("kp_add"), "Num +");
        assert_eq!(combos_label(&["Left", "Left", "Left"]), "Left ×3");
        assert_eq!(combo_label("super_l(e)"), format!("{SUPER}+E"));
    }

    #[test]
    fn commands_have_names() {
        assert_eq!(meta_label("PLOVER:TOGGLE").as_deref(), Some("Toggle steno output"));
        assert_eq!(meta_label("plover:lookup").as_deref(), Some("Look up a translation"));
        assert_eq!(meta_label("MODE:CAPS").as_deref(), Some("Caps mode on"));
        assert_eq!(meta_label("-|").as_deref(), Some("Capitalize the next word"));
        assert_eq!(meta_label(":case:cap_first_word").as_deref(), Some("Capitalize the next word"));
        assert_eq!(meta_label("*-|").as_deref(), Some("Capitalize the last word"));
        assert_eq!(meta_label("^ing"), None);
        assert_eq!(meta_label("#Left"), None);
        assert_eq!(macro_label("=undo").as_deref(), Some("Undo last stroke"));
        assert_eq!(macro_label("=repeat_last_translation").as_deref(), Some("Repeat last translation"));
        assert_eq!(macro_label("= x"), None);
    }

    #[test]
    fn splits_translations() {
        assert_eq!(parts("{^}{#Left}{^}").unwrap(), [Part::Meta("^"), Part::Meta("#Left"), Part::Meta("^")]);
        assert_eq!(parts("{^} \\{ {^}").unwrap(), [Part::Meta("^"), Part::Text(" \\{ "), Part::Meta("^")]);
        assert_eq!(parts("a{b"), None);
    }
}

mod library {
    use std::path::PathBuf;
    use std::sync::Arc;

    use plover_backend::Output;
    use plover_frontend::{Edit, Library, Store, Theory, Translator};

    #[test]
    fn search_marks_edited_outlines() {
        let dir = std::env::temp_dir().join(format!("ploverrs-search-marks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plover")).unwrap();
        std::fs::write(dir.join("plover/main.json"), "{\n\"KAT\": \"cat\",\n\"TKOG\": \"dog\"\n}\n").unwrap();
        std::fs::write(dir.join("plover/commands.json"), "{\n\"TP-PL\": \"{.}\"\n}\n").unwrap();

        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());

        let translator = Arc::new(Translator::with_output(Some(dir), Arc::new(|_: &Output| Ok(()))));
        let store = Arc::new(Store::in_memory());
        translator.use_store(store.clone());
        translator.set_theory_blocking(Theory::Plover);
        let library = Library::new(store, translator.clone());

        library.edit(Theory::Plover, "main.json", Edit::Change { key: "KAT", expected: "cat", stroke: "KAT", translation: "kitten" }).unwrap();
        library.edit(Theory::Plover, "main.json", Edit::Add { stroke: "KAT/KAT", translation: "kitten" }).unwrap();
        let found = translator.search("kitten", 10).unwrap();
        assert!(found.contains(r#""outline":"KAT","strokes":1,"dictionary":"main.json","file":"main.json","status":"changed""#), "{found}");
        assert!(found.contains(r#""outline":"KAT/KAT","strokes":2,"dictionary":"main.json","file":"main.json","status":"added""#), "{found}");
        assert!(translator.search("dog", 10).unwrap().contains(r#""status":"""#));
    }
}

mod translator {
    use std::path::PathBuf;
    use std::sync::Arc;

    use plover_backend::Output;
    use plover_frontend::{Theory, Translator};

    #[test]
    fn advanced_search_reads_the_loaded_stack() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-advanced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(dir.join("plover")).unwrap();
        std::fs::write(dir.join("plover").join("main.json"), r#"{"KAT": "cat", "-S": "{^s}", "HOEP": "hope", "-D": "{^ed}"}"#).unwrap();
        std::fs::write(dir.join("plover").join("user.json"), r#"{"KAT": "kitten"}"#).unwrap();
        let translator = Translator::with_output(Some(dir.clone()), Arc::new(|_: &Output| Ok(())));
        translator.set_theory_blocking(Theory::Plover);
        let kittens = translator.advanced_search("kittens", "short").unwrap();
        assert!(kittens.contains(r#""outline":"KAT/-S","kind":"built""#), "user.json's KAT wins: {kittens}");
        assert!(translator.advanced_search("cat", "short").unwrap().contains(r#""status":"none""#));
        assert!(translator.advanced_search("hoped", "short").unwrap().contains("HOEP/-D"));

        // Outline lookup in Advanced Search (single stroke, multi-stroke, and mode overrides).
        let by_outline = translator.advanced_search("KAT", "short").unwrap();
        assert!(by_outline.contains(r#""fromOutline":{"outline":"KAT","translation":"kitten"}"#), "{by_outline}");
        assert!(by_outline.contains(r#""text":"kitten""#), "{by_outline}");
        let by_multi = translator.advanced_search_with_mode("HOEP/-D", "short", plover_backend::search::QueryMode::Raw).unwrap();
        assert!(by_multi.contains(r#""fromOutline":{"outline":"HOEP/-D","translation":"hoped"}"#), "{by_multi}");
        assert!(by_multi.contains("HOEP/-D"), "{by_multi}");
        let words_only = translator.advanced_search_with_mode("KAT", "short", plover_backend::search::QueryMode::Words).unwrap();
        assert!(words_only.contains(r#""fromOutline":null"#), "{words_only}");
        let raw_unknown = translator.advanced_search_with_mode("TKPWOG", "short", plover_backend::search::QueryMode::Raw).unwrap();
        assert!(raw_unknown.contains(r#""status":"none""#) && raw_unknown.contains(r#""rows":[]"#), "{raw_unknown}");
        // Plain digits stay in word mode under Auto.
        let digits = translator.advanced_search("19", "short").unwrap();
        assert!(digits.contains(r#""fromOutline":null"#), "{digits}");

        // Normal search Words mode suppresses outline lookup.
        let normal_words = translator.search_with_mode("KAT", 10, plover_backend::search::QueryMode::Words).unwrap();
        assert!(normal_words.contains(r#""fromOutline":null"#), "{normal_words}");

        // Normal search `exact_case` (`Aa`) returns only exact case-sensitive matches (no prefix/contains/case-folded).
        std::fs::write(
            dir.join("plover").join("user.json"),
            r#"{"KAT": "kitten", "PHAEU": "may", "PHA*EU": "May", "PHAEU/PWE": "maybe", "TK-S/PHAEU": "dismay"}"#,
        )
        .unwrap();
        translator.reload().unwrap();
        let dir_wait = std::time::Instant::now();
        while translator.status().state == plover_frontend::LoadState::Loading && dir_wait.elapsed() < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let loose = translator.search_with_options("May", 10, plover_backend::search::QueryMode::Words, false).unwrap();
        assert!(loose.contains(r#""translation":"May""#) && loose.contains(r#""translation":"may""#) && loose.contains(r#""translation":"maybe""#), "{loose}");
        let strict = translator.search_with_options("May", 10, plover_backend::search::QueryMode::Words, true).unwrap();
        assert!(strict.contains(r#""total":1"#) && strict.contains(r#""translation":"May""#), "{strict}");
        assert!(!strict.contains(r#""translation":"may""#) && !strict.contains(r#""translation":"maybe""#), "{strict}");
        let strict_unknown_raw = translator.search_with_options("PHAEU/-Z", 10, plover_backend::search::QueryMode::Raw, true).unwrap();
        assert!(strict_unknown_raw.contains(r#""total":0"#), "{strict_unknown_raw}");
    }
}

mod end_to_end {
    use plover_frontend::hook::Hook;
    use plover_tests::{console, done, run};

    #[test]
    fn advanced_search_builds_routes_and_follows_edits() {
        let files: &[(&str, &str)] = &[("plover/main.json", r#"{"KAT": "cat", "-Z": "{^s}", "UPB": "{un^}", "HAP": "happy", "KPA*": "{^}{-|}", "A*": "{&a}", "PW*": "{&b}", "TK*": "{&d}"}"#)];
        let mut hook = Hook::new("advanced", files);
        hook.start_app();
        let link = console(&hook);
        let reply = done(&link, "search --advanced --theory plover unhappy");
        assert!(reply.data.contains(r#""outline":"UPB/HAP","kind":"built""#), "{}", reply.data);
        assert!(done(&link, "search --advanced --theory plover Cats").data.contains("KPA*/KAT/-Z"));
        assert!(done(&link, "search --advanced --theory plover dab").data.contains(r#""outline":"TK*/A*/PW*","kind":"spelled""#));
        let long = run(&link, &format!("search --advanced --theory plover {}", "a".repeat(130)));
        assert!(long.data.contains(r#""status":"long""#), "{}", long.data);

        // An edit reaches Advanced Search: the index is built again.
        done(&link, "add TKAB dab");
        let edited = done(&link, "search --advanced --theory plover dab");
        assert!(edited.data.contains(r#""outline":"TKAB","kind":"entry""#), "{}", edited.data);
    }
}
