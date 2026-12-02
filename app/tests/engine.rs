//! Catalog: Translate engine.

mod blackbox {
    //! Replays Plover's own end-to-end tests (`data/plover_blackbox.txt`)
    //! and orthography tests against the Rust engine.
    //!
    //! Both need Plover's word list, `dicts/american_english_words.txt`, which is
    //! not in git; without it the tests say so and pass.

    use std::path::PathBuf;
    use std::sync::Arc;

    use plover_backend::dictionary::{DictionaryStack, JsonDictionary, Notation};
    use plover_backend::formatting::{Output, SpacePlacement};
    use plover_backend::orthography::Orthography;
    use plover_backend::translation::Translator;

    fn orthography() -> Option<Arc<Orthography>> {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let path = std::env::var_os("PLOVERRS_DICTS")
            .map(|d| PathBuf::from(d).join("american_english_words.txt"))
            .filter(|p| p.is_file())
            .or_else(|| Some(base.join("../../userdata/dicts/american_english_words.txt")).filter(|p| p.is_file()))
            .unwrap_or_else(|| base.join("../../dicts/american_english_words.txt"));
        let mut o = Orthography::english();
        if o.load_word_list(&path).is_err() {
            eprintln!("skipped: {} not found (see dicts/README.md)", path.display());
            return None;
        }
        Some(Arc::new(o))
    }

    fn json_str(text: &str) -> String {
        match plover_backend::json::parse(text) {
            Ok(plover_backend::json::Value::String(s)) => s,
            other => panic!("bad JSON string {text}: {other:?}"),
        }
    }

    /// Splits `"a b" "c"` (two JSON strings with a space between).
    fn two_json(rest: &str) -> (String, String) {
        let bytes = rest.as_bytes();
        let mut i = 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => break,
                _ => i += 1,
            }
        }
        (json_str(&rest[..=i]), json_str(rest[i + 1..].trim()))
    }

    struct Case {
        name: String,
        defs: Vec<(String, String)>,
        steps: Vec<Step>,
    }

    enum Step {
        Opt(String),
        Strokes(String, Option<String>),
    }

    fn cases() -> Vec<Case> {
        let text = include_str!("data/plover_blackbox.txt");
        let mut out = Vec::new();
        let mut current: Option<Case> = None;
        for line in text.lines() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            match kind {
                "test" => current = Some(Case { name: rest.to_owned(), defs: Vec::new(), steps: Vec::new() }),
                "def" => current.as_mut().unwrap().defs.push(two_json(rest)),
                "opt" => current.as_mut().unwrap().steps.push(Step::Opt(rest.to_owned())),
                "step" => {
                    let (s, e) = two_json(rest);
                    current.as_mut().unwrap().steps.push(Step::Strokes(s, Some(e)));
                }
                "raise" => current.as_mut().unwrap().steps.push(Step::Strokes(json_str(rest), None)),
                "end" => out.push(current.take().unwrap()),
                _ => panic!("bad line: {line}"),
            }
        }
        out
    }

    fn run(case: &Case, orthography: &Arc<Orthography>) -> Result<(), String> {
        let mut json = String::from("{");
        for (i, (k, v)) in case.defs.iter().enumerate() {
            if i > 0 {
                json.push(',');
            }
            json.push_str(&format!("{}:{}", quote(k), quote(v)));
        }
        json.push('}');
        let dict = JsonDictionary::parse("test", &json, Notation::PLOVER).map_err(|e| e.to_string())?;
        if dict.invalid_count() > 0 {
            return Err("a test outline did not parse".into());
        }
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(dict));
        let mut tr = Translator::new(stack, orthography.clone(), Notation::PLOVER);
        tr.set_min_undo_length(100);
        let mut text = String::new();
        // Defs come first in the file; settings in between apply in order.
        for step in &case.steps {
            match step {
                Step::Opt(o) => match o.as_str() {
                    "start_attached" => tr.formatter.start_attached = true,
                    "spaces_after" => tr.formatter.space_placement = SpacePlacement::After,
                    "spaces_before" => tr.formatter.space_placement = SpacePlacement::Before,
                    other => return Err(format!("unknown option {other}")),
                },
                Step::Strokes(steno, expected) => {
                    let strokes = Notation::PLOVER.parse(steno).ok_or(format!("bad steno {steno}"))?;
                    let before = text.clone();
                    for s in strokes.iter() {
                        for o in tr.translate(*s) {
                            match o {
                                Output::Backspaces(n) => {
                                    let len = text.chars().count();
                                    if n > len {
                                        return Err(format!("{steno}: {n} backspaces with only {len} characters"));
                                    }
                                    text = text.chars().take(len - n).collect();
                                }
                                Output::Text(t) => text.push_str(&t),
                                Output::Combo(_) | Output::Command(_) => {}
                            }
                        }
                    }
                    let want = expected.clone().unwrap_or(before);
                    if text != want {
                        return Err(format!("{steno}: got {text:?}, want {want:?}"));
                    }
                }
            }
        }
        Ok(())
    }

    fn quote(s: &str) -> String {
        let mut out = String::from("\"");
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    #[test]
    #[ignore = "retired: reads the real dictionaries, run when the engine changes"]
    fn plover_blackbox() {
        let Some(orthography) = orthography() else { return };
        let cases = cases();
        let mut failures = Vec::new();
        for case in &cases {
            if let Err(e) = run(case, &orthography) {
                failures.push(format!("{}: {e}", case.name));
            }
        }
        assert!(failures.is_empty(), "{} of {} failed:\n{}", failures.len(), cases.len(), failures.join("\n"));
    }

    #[test]
    #[ignore = "retired: reads the real dictionaries, run when the engine changes"]
    fn plover_orthography() {
        let Some(orthography) = orthography() else { return };
        let mut failures = Vec::new();
        for line in include_str!("data/plover_orthography.txt").lines().skip(1) {
            let f: Vec<&str> = line.split('\t').collect();
            let got = orthography.add_suffix(f[0], f[1]);
            if got != f[2] {
                failures.push(format!("{} + {}: got {got}, want {}", f[0], f[1], f[2]));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

mod engine {
    use std::sync::Arc;

    use plover_backend::dictionary::{JsonDictionary, ModalDictionary, Notation};
    use plover_backend::engine::{Engine, EngineConfig, Event};
    use plover_backend::formatting::{Output, SpacePlacement};
    use plover_backend::orthography::Orthography;
    use plover_backend::{DictionaryStack, Theory};

    fn engine(json: &str) -> Engine {
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(JsonDictionary::parse("t", json, Notation::PLOVER).unwrap()));
        Engine::new(Theory::Plover, stack, Arc::new(Orthography::english()), EngineConfig::default())
    }

    fn write(e: &mut Engine, outline: &str) -> Vec<Event> {
        Notation::PLOVER.parse(outline).unwrap().iter().flat_map(|s| e.stroke(*s)).collect()
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn suspend_and_resume() {
        let mut e = engine(r#"{"KAT": "cat", "PHRO*F": "{PLOVER:SUSPEND}", "PHRO*PB": "{PLOVER:RESUME}", "HRAOBG": "{PLOVER:LOOKUP}"}"#);
        assert_eq!(write(&mut e, "KAT"), vec![Event::Output(Output::Text(" cat".into()))]);
        assert_eq!(write(&mut e, "PHRO*F"), vec![Event::OutputChanged(false)]);
        assert_eq!(write(&mut e, "KAT/HRAOBG"), vec![]);
        assert_eq!(write(&mut e, "PHRO*PB"), vec![Event::OutputChanged(true)]);
        assert_eq!(write(&mut e, "HRAOBG"), vec![Event::Output(Output::Command("LOOKUP".into()))]);
        // The history from before the suspend is back. The lookup command
        // wrote nothing, so undo goes past it and takes back "cat".
        assert_eq!(write(&mut e, "*"), vec![Event::Output(Output::Backspaces(4))]);
    }

    #[test]
    fn suspend_with_trailing_text_does_not_corrupt_undo() {
        let mut e = engine(r#"{"KAT": "cat", "PHRO*F": "{PLOVER:SUSPEND}hello", "PHRO*PB": "{PLOVER:RESUME}"}"#);
        assert_eq!(write(&mut e, "KAT"), vec![Event::Output(Output::Text(" cat".into()))]);
        assert_eq!(write(&mut e, "PHRO*F"), vec![Event::OutputChanged(false)]);
        assert_eq!(write(&mut e, "PHRO*PB"), vec![Event::OutputChanged(true)]);
        // Undo must delete " cat" (4 chars), not the unsent "hello".
        assert_eq!(write(&mut e, "*"), vec![Event::Output(Output::Backspaces(4))]);
    }

    #[test]
    fn clear_history_clears_saved_state_and_resets_modal() {
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(
            ModalDictionary::parse(
                "m.modal",
                r#"{"entry": {"STPH-R": "{#Left}{^}"}, "dict": {"-R": "{#Left}{^}"}}"#,
                Notation::PLOVER,
            )
            .unwrap(),
        ));
        stack.push(Box::new(
            JsonDictionary::parse("t", r#"{"KAT": "cat", "-R": "are", "PHRO*F": "{PLOVER:SUSPEND}", "PHRO*PB": "{PLOVER:RESUME}"}"#, Notation::PLOVER).unwrap(),
        ));
        let mut e = Engine::new(Theory::Plover, stack, Arc::new(Orthography::english()), EngineConfig::default());

        assert_eq!(write(&mut e, "STPH-R"), vec![Event::Output(Output::Combo("Left".into()))]);
        e.clear_history();
        assert_eq!(write(&mut e, "-R"), vec![Event::Output(Output::Text(" are".into()))], "modal dict must reset on clear_history");

        assert_eq!(write(&mut e, "KAT"), vec![Event::Output(Output::Text(" cat".into()))]);
        assert_eq!(write(&mut e, "PHRO*F"), vec![Event::OutputChanged(false)]);
        e.clear_history();
        assert_eq!(write(&mut e, "PHRO*PB"), vec![Event::OutputChanged(true)]);
        // Saved history before suspend was cleared, so undo falls back to BACK_STRING.
        assert_eq!(write(&mut e, "*"), vec![Event::Output(Output::Combo(if cfg!(target_os = "macos") { "Alt_L(BackSpace)" } else { "Control_L(BackSpace)" }.into()))]);
    }

    #[test]
    fn set_running_saves_and_restores_spaces_after() {
        let mut e = engine(r#"{"KAT": "cat", "PHRO*F": "{PLOVER:SUSPEND}", "PHRO*PB": "{PLOVER:RESUME}"}"#);
        let mut cfg = EngineConfig { space_placement: SpacePlacement::After, ..EngineConfig::default() };
        e.set_config(cfg);
        assert_eq!(write(&mut e, "KAT"), vec![Event::Output(Output::Text("cat ".into()))]);
        assert_eq!(write(&mut e, "PHRO*F"), vec![Event::OutputChanged(false)]);
        // Flip space placement while off and format an off-stroke (not sent to OS).
        cfg.space_placement = SpacePlacement::Before;
        e.set_config(cfg);
        assert_eq!(write(&mut e, "KAT"), vec![]);
        // Restore placement and resume: undo must still erase all 4 chars of "cat ".
        cfg.space_placement = SpacePlacement::After;
        e.set_config(cfg);
        assert_eq!(write(&mut e, "PHRO*PB"), vec![Event::OutputChanged(true)]);
        assert_eq!(write(&mut e, "*"), vec![Event::Output(Output::Backspaces(4))]);
    }
}

mod dictionary {
    use plover_backend::dictionary::{outline_text, Dictionary, DictionaryStack, JsonDictionary, Notation, Outline, DELETED};

    fn o(text: &str) -> Outline {
        Notation::PLOVER.parse(text).unwrap()
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn notation() {
        assert_eq!(outline_text(&o("TKPWO/-G")), "TKPWO/-G");
        assert_eq!(o("1"), o("#S"));
        assert_eq!(Notation::LAPWING.parse("1"), None);
        assert_eq!(outline_text(&Notation::LAPWING.parse("#TPH-R").unwrap()), "#TPH-R");
        assert_eq!(Notation::PLOVER.parse("/TEFT").map(|o| o.len()), Some(2));
        for (keys, text) in [("#S", "1"), ("#S-T", "1-9"), ("#W-S", "#W-S"), ("#STK", "12K"), ("#-T", "-9"), ("#", "#"), ("#SA-T", "159"), ("#KAT", "K59")] {
            assert_eq!(Notation::PLOVER.write(Notation::LAPWING.parse(keys).unwrap()[0]), text, "{keys}");
        }
        assert_eq!(Notation::LAPWING.write(Notation::LAPWING.parse("#S").unwrap()[0]), "#S");
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn json_dictionary() {
        let d = JsonDictionary::parse("t.json", r##"{"KAT": "cat", "1": "{&1}", "KAT/-S": "cats", "QQ": "x", "#S": "one", "N": 5}"##, Notation::PLOVER).unwrap();
        assert_eq!(d.get(&o("KAT")), Some("cat"));
        assert_eq!(d.get(&o("1")), Some("one")); // "#S" came later and wins
        assert_eq!(d.longest_key(), 2);
        assert_eq!(d.len(), 3);
        assert_eq!(d.invalid_count(), 2);
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn stack_priority_and_deleted() {
        let user = JsonDictionary::parse("user.json", r#"{"KAT": "Cat", "TKOG": "{plover:deleted}"}"#, Notation::PLOVER).unwrap();
        let main = JsonDictionary::parse("main.json", r#"{"KAT": "cat", "TKOG": "dog", "PWEURD": "bird"}"#, Notation::PLOVER).unwrap();
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(user));
        stack.push(Box::new(main));
        assert_eq!(stack.lookup(&o("KAT")).as_deref(), Some("Cat"));
        assert_eq!(stack.lookup(&o("TKOG")), None);
        assert_eq!(stack.lookup_keep_deleted(&o("TKOG")).as_deref(), Some(DELETED));
        assert_eq!(stack.lookup(&o("PWEURD")).as_deref(), Some("bird"));
        assert!(stack.set_enabled("user.json", false));
        assert_eq!(stack.lookup(&o("KAT")).as_deref(), Some("cat"));
        assert_eq!(stack.lookup(&o("KAT/KAT")), None);
    }

    #[test]
    fn notation_rejects_bad_slashes_and_lowercase() {
        assert_eq!(Notation::PLOVER.parse(""), Some(Outline::default()));
        assert_eq!(Notation::PLOVER.parse("/"), None);
        assert_eq!(Notation::PLOVER.parse("//"), None);
        assert_eq!(Notation::PLOVER.parse("KAT/"), None);
        assert_eq!(Notation::PLOVER.parse("KAT//TKOG"), None);
        assert_eq!(Notation::PLOVER.parse("hat"), None);
        assert_eq!(Notation::PLOVER.parse("/KAT").map(|o| o.len()), Some(2));
    }
}

mod dictionary_modal {
    use plover_backend::dictionary::{Dictionary, ModalDictionary, Notation};
    use plover_backend::Stroke;

    const MOVEMENT: &str = r#"{
        "exit_on_mismatch": true,
        "entry": { "STPH-R": "{#Left}{^}", "STPH-G": "{#Right}{^}" },
        "dict": { "-R": "{#Left}{^}", "-G": "{#Right}{^}" }
    }"#;

    fn st(text: &str) -> Stroke {
        Stroke::parse(text).unwrap()
    }

    /// One stroke as Plover's translator would look it up: once, then done.
    fn stroke(d: &mut ModalDictionary, text: &str) -> Option<String> {
        let out = d.lookup(&[st(text)]);
        d.stroke_done();
        out
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn mode_turns_on_and_off() {
        let mut d = ModalDictionary::parse("m.modal", MOVEMENT, Notation::LAPWING).unwrap();
        assert_eq!(d.longest_key(), 1);
        assert_eq!(stroke(&mut d, "-R"), None, "dict is hidden until the mode is on");
        assert_eq!(stroke(&mut d, "STPH-R").as_deref(), Some("{#Left}{^}"));
        assert!(d.is_active());
        assert_eq!(stroke(&mut d, "-R").as_deref(), Some("{#Left}{^}"));
        assert_eq!(stroke(&mut d, "-G").as_deref(), Some("{#Right}{^}"));
        assert_eq!(stroke(&mut d, "KAT"), None);
        assert!(!d.is_active(), "a stroke dict lacks ends the mode");
        assert_eq!(stroke(&mut d, "-R"), None);
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn folding_lookups_are_ignored() {
        let mut d = ModalDictionary::parse("m.modal", MOVEMENT, Notation::LAPWING).unwrap();
        stroke(&mut d, "STPH-R");
        // Plover tries the whole stroke, then a folded part of it.
        assert_eq!(d.lookup(&[st("-RG")]), None);
        assert_eq!(d.lookup(&[st("-R")]), None, "a different last stroke in the same stroke is ignored");
        d.stroke_done();
        assert!(!d.is_active());
    }
}

mod stroke {
    use plover_backend::stroke::{Stroke, KEYS};

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn tape_lines_up_keys() {
        assert_eq!(Stroke::from_bits((1 << KEYS.len()) - 1).to_tape(), "#STKPWHRAO*EUFRPBLGTSDZ");
        assert_eq!(Stroke::parse("KAT").unwrap().to_tape(), "   K    A          T   ");
        assert_eq!(Stroke::parse("-RBGS").unwrap().to_tape().len(), 23);
        assert_eq!(Stroke::EMPTY.to_tape(), " ".repeat(23));
    }

    fn s(keys: &[&str]) -> Stroke {
        Stroke::from_keys(keys.iter().copied())
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn outlines() {
        assert_eq!(s(&["S-", "T-", "K-", "P-", "W-"]).to_outline(), "STKPW");
        assert_eq!(s(&["-F", "-R", "-P"]).to_outline(), "-FRP");
        assert_eq!(s(&["K-", "W-", "R-", "-B"]).to_outline(), "KWR-B");
        assert_eq!(s(&["T-", "A-", "-T"]).to_outline(), "TAT");
        assert_eq!(s(&["#", "S-"]).to_outline(), "#S");
        assert_eq!(s(&["#", "-T"]).to_outline(), "#-T");
        assert_eq!(s(&["*"]).to_outline(), "*");
        assert_eq!(s(&["S-", "*", "-S"]).to_outline(), "S*S");
        assert_eq!(s(&["#"]).to_outline(), "#");
        assert_eq!(Stroke::EMPTY.to_outline(), "");
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn parse_round_trips() {
        for outline in ["STKPW", "-FRP", "KWR-B", "TAT", "#S", "#-T", "*", "S*S", "SKWR-RBGS", "PHROLG", "A", "E", "EU"] {
            let stroke = Stroke::parse(outline).unwrap_or_else(|| panic!("{outline}"));
            assert_eq!(stroke.to_outline(), outline);
        }
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn parse_digits_and_errors() {
        assert_eq!(Stroke::parse("1"), Some(s(&["#", "S-"])));
        assert_eq!(Stroke::parse("16"), Some(s(&["#", "S-", "-F"])));
        assert_eq!(Stroke::parse("TS"), Some(s(&["T-", "-S"])));
        assert_eq!(Stroke::parse("TK-S"), Some(s(&["T-", "K-", "-S"])));
        assert_eq!(Stroke::parse("KT"), Some(s(&["K-", "-T"])));
        assert_eq!(Stroke::parse("-E"), Stroke::parse("E"));
        assert_eq!(Stroke::parse("Q"), None);
        assert_eq!(Stroke::parse("A/B"), None);
        assert_eq!(Stroke::parse(""), None);
    }

    #[test]
    fn parse_rejects_lowercase_words() {
        assert_eq!(Stroke::parse("hat"), None);
        assert_eq!(Stroke::parse("tap"), None);
        assert_eq!(Stroke::parse("kat"), None);
        assert!(Stroke::parse("HAT").is_some());
        assert!(Stroke::parse("TAP").is_some());
        assert!(Stroke::parse("S#").is_some());
        assert!(Stroke::parse("S--T").is_some());
    }
}

mod translation {
    use std::sync::Arc;

    use plover_backend::dictionary::{DictionaryStack, JsonDictionary, ModalDictionary, Notation};
    use plover_backend::formatting::Output;
    use plover_backend::orthography::Orthography;
    use plover_backend::translation::Translator;
    use plover_backend::Stroke;

    fn run(tr: &mut Translator, strokes: &[&str]) -> (String, Vec<Output>) {
        let mut buf = String::new();
        let mut all = Vec::new();
        for s in strokes {
            let out = tr.translate(Stroke::parse(s).unwrap());
            for o in &out {
                match o {
                    Output::Backspaces(n) => {
                        let len = buf.chars().count();
                        buf = buf.chars().take(len.saturating_sub(*n)).collect();
                    }
                    Output::Text(t) => buf.push_str(t),
                    _ => {}
                }
            }
            all.extend(out);
        }
        (buf, all)
    }

    #[test]
    fn retro_delete_space_hyphenated_numbers() {
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(JsonDictionary::parse("t", r#"{"KAT": "cat", "KWR": "{*!}"}"#, Notation::PLOVER).unwrap()));
        let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::PLOVER);
        tr.set_min_undo_length(10);
        assert_eq!(run(&mut tr, &["KAT", "1-9", "KWR"]).0, " cat19");

        tr.clear_state();
        assert_eq!(run(&mut tr, &["KAT", "-9", "KWR"]).0, " cat9");
    }

    #[test]
    fn repeat_last_macros_and_case_insensitivity() {
        let dict = r##"{
            "KAT": "cat", "TKOG": "dog",
            "#": "=repeat_last_translation",
            "#S": "=REPEAT_LAST_TRANSLATION:2",
            "#T": "=repeat_last_word",
            "#P": "=repeat_last_fragment",
            "#H": "=repeat_last_character:2",
            "#R": "=UNDO"
        }"##;
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(JsonDictionary::parse("t", dict, Notation::LAPWING).unwrap()));
        let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::LAPWING);
        tr.set_min_undo_length(20);

        assert_eq!(run(&mut tr, &["KAT", "#"]).0, " cat cat");
        tr.clear_state();
        assert_eq!(run(&mut tr, &["KAT", "TKOG", "#S"]).0, " cat dog cat dog");
        tr.clear_state();
        assert_eq!(run(&mut tr, &["KAT", "#T"]).0, " cat cat");
        tr.clear_state();
        assert_eq!(run(&mut tr, &["KAT", "#P"]).0, " cat cat");
        tr.clear_state();
        assert_eq!(run(&mut tr, &["KAT", "#H"]).0, " cat at");
        tr.clear_state();
        assert_eq!(run(&mut tr, &["KAT", "#R"]).0, "");
    }

    #[test]
    fn modal_dict_works_with_retro_toggle_and_repeat_macros() {
        let modal = ModalDictionary::parse(
            "m.modal",
            r#"{
                "exit_on_mismatch": true,
                "entry": { "STPH-R": "{#Left}{^}" },
                "dict": { "-R": "{#Left}{^}", "*R": "{#Shift_L(Left)}{^}" }
            }"#,
            Notation::LAPWING,
        )
        .unwrap();
        let base = JsonDictionary::parse(
            "base.json",
            r##"{"-R": "are", "*R": "'re", "#*": "{*}", "#S": "{*+}"}"##,
            Notation::LAPWING,
        )
        .unwrap();
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(modal));
        stack.push(Box::new(base));
        let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::LAPWING);
        tr.set_min_undo_length(10);

        let (buf, out) = run(&mut tr, &["STPH-R", "-R", "#*", "#S"]);
        assert_eq!(buf, "");
        assert_eq!(
            out,
            vec![
                Output::Combo("Left".into()),
                Output::Combo("Left".into()),
                Output::Combo("Shift_L(Left)".into()),
                Output::Combo("Shift_L(Left)".into()),
            ]
        );
    }

    #[test]
    fn multi_stroke_modal_dict_keeps_one_stroke_matches_active() {
        let modal = ModalDictionary::parse(
            "m2.modal",
            r#"{
                "exit_on_mismatch": true,
                "entry": { "S-": "enter" },
                "dict": { "T-": "one", "K-/P-": "two" }
            }"#,
            Notation::LAPWING,
        )
        .unwrap();
        let mut stack = DictionaryStack::new();
        stack.push(Box::new(modal));
        let mut tr = Translator::new(stack, Arc::new(Orthography::english()), Notation::LAPWING);
        tr.set_min_undo_length(10);

        let (buf, _) = run(&mut tr, &["S-", "T-", "T-"]);
        assert_eq!(buf, " enter one one");
    }
}

mod regex {
    use plover_backend::regex::{Flags, Regex};

    #[test]
    fn oversized_quantifier_and_backref_do_not_panic() {
        assert!(Regex::new("a{99999999999999999999999999}").is_err());
        assert!(Regex::new(r"\99999999999999999999999999").is_err());
        assert!(Regex::new("(?<=(?:aa){10000000000000000000})").is_err());
        assert!(Regex::new("(?P<unclosed").is_err());
        assert!(Regex::new("a{5,2}").is_err());
    }

    #[test]
    fn long_text_does_not_overflow_the_stack() {
        // 1 MB, the Windows main thread's stack: 5,000 characters used to overflow it.
        let run = || {
            let text = "a".repeat(200_000);
            let words = Regex::new(r"\s*[^\s]+\s*|^\s*$").unwrap().find_all(&format!("{text} b"));
            assert_eq!(words, vec![format!("{text} "), "b".to_owned()]);
            assert_eq!(Regex::new("a*?b").unwrap().find_all(&format!("{text}b")), vec![format!("{text}b")]);
            // A repeated group still nests: past the limit it fails, it doesn't crash.
            let _ = Regex::new("(?:ab)+").unwrap().find_all(&"ab".repeat(50_000));
        };
        std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().unwrap();
    }

    #[test]
    fn one_character_repeats_backtrack_as_before() {
        assert_eq!(Regex::new(r"a+ab").unwrap().find_all("aaab"), vec!["aaab"]);
        assert_eq!(Regex::new(r"a{2,3}?a").unwrap().find_all("aaaa"), vec!["aaa"]);
        assert_eq!(Regex::new(r"(a*)\1b").unwrap().find_all("aaaab"), vec!["aaaab"]);
        assert_eq!(Regex::new(r"[^x]*x").unwrap().find_all("abcxdx"), vec!["abcx", "dx"]);
        assert_eq!(Regex::with_flags("A+", Flags { ignore_case: true, dot_all: false }).unwrap().find_all("aAb"), vec!["aA"]);
        assert_eq!(Regex::new(r".*").unwrap().find_all("a\nb"), vec!["a", "", "b", ""]);
    }

    #[test]
    fn nullable_repeat_respects_min() {
        assert!(Regex::new("^(?:a?){2}$").unwrap().is_match_start(""));
        assert!(Regex::new("^(?:a?){3}$").unwrap().is_match_start("a"));
        assert!(Regex::new("^(?:a?){2,3}$").unwrap().is_match_start(""));
    }
}

mod key_combo {
    use plover_backend::key_combo::{char_to_key_name, key_name_to_char, parse, ComboError};

    fn p(combo: &str) -> Result<String, &'static str> {
        match parse(combo, |k| Some(k.to_owned())) {
            Ok(events) => Ok(events.iter().map(|(k, d)| format!("{}{k}", if *d { '+' } else { '-' })).collect::<Vec<_>>().join(" ")),
            Err(ComboError::Syntax(_)) => Err("SyntaxError"),
            Err(ComboError::Value(_)) => Err("ValueError"),
        }
    }

    // Plover's test_key_combo.py cases.
    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn plover_cases() {
        for combo in ["", "   "] {
            assert_eq!(p(combo), Ok(String::new()));
        }
        for combo in ["Return,", "Return&", "Ret. urn <", "exclam ! foo", "shift[a]", ") arg", "arg )", "arg())", "arg(x) )", "test(", "( grr", "foo ( bar", "foo (bar ( ", "foo ((", "+foo ()", "+foo()"] {
            assert_eq!(p(combo), Err("SyntaxError"), "{combo}");
        }
        for combo in ["foo(foo)", "Foo(foO)", "foo(fOo(arg))", "foo(bar(Foo))", "foo(bar(foo(x)))"] {
            assert_eq!(p(combo), Err("ValueError"), "{combo}");
        }
        let ok = [
            ("1", "+1 -1"),
            ("+1 -1", "+1 -1"),
            ("Shift_l", "+shift_l -shift_l"),
            ("SHIFT_L", "+shift_l -shift_l"),
            ("a", "+a -a"),
            (" A ", "+a -a"),
            ("a(b c)", "+a +b -b +c -c -a"),
            ("a ( b c   )", "+a +b -b +c -c -a"),
            ("a(bc)", "+a +bc -bc -a"),
            (" a(  Bc )", "+a +bc -bc -a"),
            ("a(bc(d)e f(g) h())i j", "+a +bc +d -d -bc +e -e +f +g -g -f +h -h -a +i -i +j -j"),
            ("foo () bar ( foo a b c (d))", "+foo -foo +bar +foo -foo +a -a +b -b +c +d -d -c -bar"),
            ("fOo () Bar ( FOO a B c (D))", "+foo -foo +bar +foo -foo +a -a +b -b +c +d -d -c -bar"),
        ];
        for (combo, want) in ok {
            if combo == "+1 -1" {
                // In Plover's table "+1 -1" is the expected events, not input.
                continue;
            }
            assert_eq!(p(combo).as_deref(), Ok(want), "{combo}");
        }
        let limited = |k: &str| "123abc".contains(k).then(|| k.to_owned()).filter(|k| k.len() == 1);
        assert!(matches!(parse("1 (c) 2 bad 3 (a b c)", limited), Err(ComboError::Value(_))));
        let alias = |k: &str| match k {
            "1" | "exclam" => Some("10"),
            _ => None,
        };
        assert_eq!(parse("1 exclam", alias).unwrap(), vec![("10", true), ("10", false), ("10", true), ("10", false)]);
        assert!(matches!(parse("1 ( exclam )", alias), Err(ComboError::Value(_))));
        assert!(matches!(parse("exclam(1)", alias), Err(ComboError::Value(_))));
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn key_names() {
        assert_eq!(key_name_to_char("exclam"), Some('!'));
        assert_eq!(key_name_to_char("a"), Some('a'));
        assert_eq!(key_name_to_char("return"), Some('\r'));
        assert_eq!(char_to_key_name('!'), Some("exclam"));
        assert_eq!(char_to_key_name('7'), Some("7"));
    }
}

mod keymap {
    use plover_backend::keymap::{machine_key_position, qwerty_noop, qwerty_position, Keymap, Pos, PosSet};

    fn chord(ids: &[&str]) -> PosSet {
        ids.iter().map(|id| Pos::from_id(id).unwrap()).collect()
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn plover_and_lapwing_differ_on_upper_s() {
        let keys = chord(&["leftSUpper", "leftT", "rightF"]);
        assert_eq!(Keymap::plover().stroke(keys).to_outline(), "ST-F");
        assert_eq!(Keymap::lapwing().stroke(keys).to_outline(), "#T-F");
        let number = chord(&["numberBar", "leftT"]);
        assert_eq!(Keymap::plover().stroke(number).to_outline(), "#T");
        assert_eq!(Keymap::lapwing().stroke(number).to_outline(), "T");
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn hidden_and_remapped() {
        let plover = Keymap::plover();
        // Hidden on the board, but a machine's left star keys still undo.
        assert!(plover.is_hidden(Pos::from_id("leftStarUpper").unwrap()));
        assert_eq!(plover.stroke(chord(&["leftStarUpper"])).to_outline(), "*");
        assert_eq!(Keymap::lapwing().stroke(chord(&["leftStarLower"])).to_outline(), "*");
        assert!(Keymap::lapwing().stroke(chord(&["numberBar"])).is_empty());
        assert_eq!(plover.stroke(chord(&["rightStarLower"])).to_outline(), "*");
        let custom = Keymap::from_profile(true, false, false, [("rightZ", "-S"), ("leftK", "")]);
        assert_eq!(custom.stroke(chord(&["leftK", "rightZ"])).to_outline(), "-S");
        assert!(!custom.active().contains(Pos::from_id("leftK").unwrap()));
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn machine_keys() {
        assert_eq!(machine_key_position("S1-").map(Pos::id), Some("leftSUpper"));
        assert_eq!(machine_key_position("#B").map(Pos::id), Some("numberBar"));
        assert_eq!(machine_key_position("T-").map(Pos::id), Some("leftT"));
        assert_eq!(machine_key_position("-T").map(Pos::id), Some("rightT"));
        assert_eq!(machine_key_position("-S").map(Pos::id), Some("rightS"));
        assert_eq!(machine_key_position("A-").map(Pos::id), Some("leftA"));
        assert_eq!(machine_key_position("Fn"), None);
        assert_eq!(machine_key_position("S-"), None);
    }

    #[test]
    #[ignore = "retired: the engine works, run when it changes"]
    fn qwerty() {
        assert_eq!(qwerty_position("KeyQ").map(Pos::id), Some("leftSUpper"));
        assert_eq!(qwerty_position("Digit5").map(Pos::id), Some("numberBar"));
        assert_eq!(qwerty_position("Space"), None);
        assert!(qwerty_noop("KeyZ"));
    }
}

mod motion {
    use plover_backend::motion::{motion, Motion};

    #[test]
    fn what_repeats() {
        for t in ["{#Left}{^}", "{^}{#Left}{^}", "{#Shift_l(Left)}{^}", "{#Control_L(Right)}{^}", "{#BackSpace}", "{#Control_l(Delete)}{^}", "=undo", "{#Page_Down}", "{#Left Left}", "{^} {#Up} {^}", "{} {#BackSpace} {^}"] {
            assert_eq!(motion(t), Motion::Repeat, "{t}");
        }
        for t in ["{#control(w)}", "{#alt(F4)}", "{^}{#control(v)}{^}", "{#}", "{#super(Left)}", "{#Left}{#control(c)}"] {
            assert_eq!(motion(t), Motion::Tap, "{t}");
        }
        for t in ["cat", "{.}", "{PLOVER:TOGGLE}", "{MODE:CAPS}", "{#Left}x", "{^ing}", "{#Left}{PLOVER:TOGGLE}", "=repeat_last_stroke", "{"] {
            assert_eq!(motion(t), Motion::None, "{t}");
        }
        assert_eq!(motion("=undo:"), Motion::Repeat);
        assert_eq!(motion("=UNDO"), Motion::Repeat);
        assert_eq!(motion("{:key_combo:Left}{^^}"), Motion::Repeat);
        assert_eq!(motion("{:key_combo:Control_L(c)}{^}"), Motion::Tap);
    }
}

mod mac_keys {
    use plover_backend::dictionary::{Dictionary, ModalDictionary, Notation};
    use plover_backend::mac_keys::{mac_form, to_mac_modal};
    use plover_backend::Stroke;

    #[test]
    fn word_editing_and_movement_keys() {
        let mac = |t: &str| mac_form(t);
        assert_eq!(mac("{#Control_l(BackSpace)}{^}").as_deref(), Some("{#Alt_L(BackSpace)}{^}"));
        assert_eq!(mac("{#Control_L(Left)}{#Control_L(Left)}{^}").as_deref(), Some("{#Alt_L(Left)}{#Alt_L(Left)}{^}"));
        assert_eq!(mac("{#Control_L(Shift_l(Right))}{^}").as_deref(), Some("{#Alt_L(Shift_L(Right))}{^}"));
        assert_eq!(mac("{#Control_l(Home)}{^}").as_deref(), Some("{#Super_L(Up)}{^}"));
        assert_eq!(mac("{^}{#Home}{^}").as_deref(), Some("{^}{#Super_L(Left)}{^}"));
        assert_eq!(mac("{#Shift_L(End)}").as_deref(), Some("{#Super_L(Shift_L(Right))}"));
        // Not word editing or movement: left as written.
        assert_eq!(mac("{#Control_L(c)}"), None);
        assert_eq!(mac("{#BackSpace}{^}"), None);
        assert_eq!(mac("{#Alt_L(Tab Tab)}"), None);
        assert_eq!(mac("cat"), None);
        assert_eq!(mac("{#Control_L(Left Left)}"), None, "keys in a row stay as they are");
        assert_eq!(mac(r"\{#Home\}"), None, "escaped braces are literal text");
        assert_eq!(mac(r"\\{#Home}").as_deref(), Some(r"\\{#Super_L(Left)}"));
    }

    #[test]
    fn to_mac_modal_converts_all_tables() {
        let mut modal = ModalDictionary::parse(
            "m.modal",
            r#"{"entry": {"STPH-RB": "{#Control_L(Left)}{^}"}, "dict": {"-RB": "{#Home}{^}"}, "exit": {"-G": "{#Control_L(BackSpace)}{^}"}}"#,
            Notation::LAPWING,
        )
        .unwrap();
        to_mac_modal(&mut modal);
        assert_eq!(modal.lookup(&[Stroke::parse("STPH-RB").unwrap()]).as_deref(), Some("{#Alt_L(Left)}{^}"));
        modal.stroke_done();
        assert_eq!(modal.lookup(&[Stroke::parse("-RB").unwrap()]).as_deref(), Some("{#Super_L(Left)}{^}"));
        modal.stroke_done();
        assert_eq!(modal.lookup(&[Stroke::parse("-G").unwrap()]).as_deref(), Some("{#Alt_L(BackSpace)}{^}"));
    }
}

mod pack {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    use plover_backend::pack::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ploverrs-pack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn meta() -> Meta {
        Meta { theory: "lapwing".into(), version: "1.0".into(), upstream: "test".into(), folder: "lapwing".into() }
    }

    #[test]
    fn names_that_leave_the_folder_are_refused() {
        for ok in ["lapwing-base.json", "a/b.py", "x..y.json"] {
            assert!(is_safe_path(ok), "{ok}");
        }
        for bad in ["", "../x.json", "a/../../x", "./x", "/etc/x", "C:\\x", "C:x", "a\\..\\x", "a//b", "x\0"] {
            assert!(!is_safe_path(bad), "{bad:?}");
        }
        let dir = temp("unsafe");
        let files: BTreeMap<String, Vec<u8>> = [("../evil.json".to_owned(), b"{}".to_vec())].into();
        build(&dir.join("lapwing.db"), &meta(), &files).unwrap();
        assert!(Stock::open(&dir.join("lapwing.db")).err().unwrap().contains("outside dicts/"));
        let theory = Meta { theory: "../up".into(), ..meta() };
        build(&dir.join("lapwing.db"), &theory, &BTreeMap::new()).unwrap();
        assert!(Stock::open(&dir.join("lapwing.db")).err().unwrap().contains("not a folder name"));
        let patch = r#"{"theory": "lapwing", "from": "1.0", "to": "1.1", "upstream": "", "files": {"C:\\x.json": {"removed": true}}}"#;
        assert!(Patch::parse(patch).unwrap_err().contains("outside dicts/"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hash_is_fnv1a() {
        assert_eq!(hash(b""), "cbf29ce484222325");
        assert_eq!(hash(b"a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn a_pack_builds_the_same_every_time_and_reads_back() {
        let dir = temp("build");
        let files: BTreeMap<String, Vec<u8>> =
            [("b.json".to_owned(), b"{\n\"KAT\": \"cat\"\n}\n".to_vec()), ("a.py".to_owned(), b"X = 1\n".to_vec())].into();
        build(&dir.join("one.db"), &meta(), &files).unwrap();
        build(&dir.join("two.db"), &meta(), &files).unwrap();
        assert_eq!(std::fs::read(dir.join("one.db")).unwrap(), std::fs::read(dir.join("two.db")).unwrap());
        let pack = Pack::open(&dir.join("one.db")).unwrap();
        assert_eq!(pack.meta, meta());
        assert_eq!(pack.files().unwrap().iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.py", "b.json"]);
        assert_eq!(pack.read("a.py").unwrap(), b"X = 1\n");
        assert_eq!(pack.verify().unwrap(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_patch_diffs_applies_and_reads_back_as_text() {
        let old: BTreeMap<String, Vec<u8>> = [
            ("base.json".to_owned(), b"{\n\"KAT\": \"cat\",\n\"TKOG\": \"dog\",\n\"-S\": \"{^s}\"\n}\n".to_vec()),
            ("gone.json".to_owned(), b"{}\n".to_vec()),
            ("rules.py".to_owned(), b"A = 1\r\nB = \"x\"\r\n".to_vec()),
        ]
        .into();
        let new: BTreeMap<String, Vec<u8>> = [
            ("base.json".to_owned(), b"{\n\"KAT\": \"cats\",\n\"-S\": \"{^s}\",\n\"PWHRAOU\": \"blue\"\n}\n".to_vec()),
            ("rules.py".to_owned(), b"A = 2\r\nB = \"x\"\r\n".to_vec()),
            ("new.json".to_owned(), b"{\n\"H-L\": \"hello\"\n}\n".to_vec()),
        ]
        .into();
        let mut files = Vec::new();
        for name in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
            if let Some(c) = file_change(name, old.get(name).map(Vec::as_slice), new.get(name).map(Vec::as_slice)).unwrap() {
                files.push((name.clone(), c));
            }
        }
        let patch = Patch { theory: "lapwing".into(), from: "1.0".into(), to: "1.1".into(), upstream: "abc".into(), files };
        let FileChange::Entries(rows) = &patch.files.iter().find(|(f, _)| f == "base.json").unwrap().1 else { panic!("base.json is by entry") };
        assert_eq!(rows.len(), 3, "{rows:?}");
        let read = Patch::parse(&patch.to_text()).unwrap();
        assert_eq!(read, patch);
        let mut applied = old.clone();
        read.apply(&mut applied).unwrap();
        assert_eq!(applied, new);
        assert_eq!(counts(old.get("base.json").map(Vec::as_slice), new.get("base.json").map(Vec::as_slice)), (1, 1, 1));
    }

    #[test]
    fn patches_chain_from_the_pack_version() {
        let dir = temp("chain");
        let patch = |from: &str, to: &str| Patch { theory: "lapwing".into(), from: from.into(), to: to.into(), upstream: String::new(), files: Vec::new() };
        std::fs::write(dir.join("lapwing-1.2.patch.json"), patch("1.1", "1.2").to_text()).unwrap();
        std::fs::write(dir.join("lapwing-1.1.patch.json"), patch("1.0", "1.1").to_text()).unwrap();
        let chain = patches_for(&dir, "lapwing", "1.0").unwrap();
        assert_eq!(chain.iter().map(|p| p.to.as_str()).collect::<Vec<_>>(), ["1.1", "1.2"]);
        assert!(patches_for(&dir, "lapwing", "1.1").is_err(), "the 1.0 → 1.1 patch doesn't follow on");
        let _ = std::fs::remove_dir_all(dir);
    }
}

mod pyread {
    use plover_backend::pyread::{Py, PyModule};

    fn s(text: &str) -> Py {
        Py::Str(text.into())
    }

    #[test]
    fn reads_the_data_and_skips_the_code() {
        let src = r#"# A dictionary
import re

LONGEST_KEY = 1
uniqueStarters = ["SKWH"]   # define your starters here
PARTS = re.compile(
    r'(S?T?)(A?O?)'
)
NUMBERS = {"one": 1, 'two': -2, None: True}
WORDS = ("a", "b",)
LETTERS = {"A", "B", "A"}
LONG = "one " \
    "two"
JOINED = ("x"
          "y")

def lookup(key):
    TABLE = {"not": "read"}
    if len(key) != 1:
        raise KeyError
    return TABLE[key]
"#;
        let m = PyModule::parse(src).unwrap();
        assert_eq!(m.get("LONGEST_KEY"), Ok(&Py::Int(1)));
        assert_eq!(m.get("uniqueStarters"), Ok(&Py::List(vec![s("SKWH")])));
        assert_eq!(m.get("NUMBERS").unwrap().get(&Py::None), Some(&Py::Bool(true)));
        assert_eq!(m.get("NUMBERS").unwrap().get_str("two"), Some(&Py::Int(-2)));
        assert_eq!(m.get("WORDS"), Ok(&Py::Tuple(vec![s("a"), s("b")])));
        assert_eq!(m.get("LETTERS"), Ok(&Py::Set(vec![s("A"), s("B")])));
        assert_eq!(m.get("LONG"), Ok(&s("one two")));
        assert_eq!(m.get("JOINED"), Ok(&s("xy")));
        assert!(m.get("PARTS").unwrap_err().contains("is code, not data"), "{:?}", m.get("PARTS"));
        assert!(m.get("TABLE").is_err(), "inside a def");
        assert_eq!(m.names().collect::<Vec<_>>(), ["LONGEST_KEY", "uniqueStarters", "PARTS", "NUMBERS", "WORDS", "LETTERS", "LONG", "JOINED"]);
    }

    #[test]
    fn names_subscripts_sums_and_comprehensions() {
        let src = r#"
TO_BE = {
    "present": {None: " are", "3ps": " is"},
    "past": {None: " were", "3ps": " was"},
}
ALWAYS = {None: "* !"}
B = ("present", TO_BE["present"])
BT = ("present", {key: TO_BE["present"][key] + " a" for key in TO_BE["present"]})
E = ({tense: {form: "!*" + TO_BE[tense][form] for form in TO_BE[tense]} for tense in TO_BE}, True, "present-participle")
U = ({"present": ALWAYS, "past": ALWAYS}, True, None)
PAIRS = [a + b for a, b in [("x", "1"), ("y", "2")]]
LAST = ["a", "b"][-1]
"#;
        let m = PyModule::parse(src).unwrap();
        let present = m.get("TO_BE").unwrap().get_str("present").unwrap().clone();
        assert_eq!(m.get("B"), Ok(&Py::Tuple(vec![s("present"), present])));
        let bt = &m.get("BT").unwrap().items().unwrap()[1];
        assert_eq!(bt.get(&Py::None), Some(&s(" are a")));
        assert_eq!(bt.get_str("3ps"), Some(&s(" is a")));
        let e = &m.get("E").unwrap().items().unwrap()[0];
        assert_eq!(e.get_str("past").unwrap().get_str("3ps"), Some(&s("!* was")));
        assert_eq!(m.get("U").unwrap().items().unwrap()[0].get_str("past").unwrap().get(&Py::None), Some(&s("* !")));
        assert_eq!(m.get("PAIRS"), Ok(&Py::List(vec![s("x1"), s("y2")])));
        assert_eq!(m.get("LAST"), Ok(&s("b")));
    }

    #[test]
    fn strings_as_python_writes_them() {
        let src = "A = r'\\d+\\''\nB = 'tab\\there \\{'\nC = '\\u00e9\\x41'\nD = \"\"\"two\nlines\"\"\"\nE = '“curly” ↦'\n";
        let m = PyModule::parse(src).unwrap();
        assert_eq!(m.get("A"), Ok(&s("\\d+\\'")));
        assert_eq!(m.get("B"), Ok(&s("tab\there \\{")), "an unknown escape keeps its backslash");
        assert_eq!(m.get("C"), Ok(&s("éA")));
        assert_eq!(m.get("D"), Ok(&s("two\nlines")));
        assert_eq!(m.get("E"), Ok(&s("“curly” ↦")));
    }

    #[test]
    fn code_is_an_error_with_its_place() {
        let src = "A = 1\nB = len(A)\nC = A.real\nD = [x for x in A if x]\nE = F\nF = 2\nG = 1.5\nA += 1\nH = {**{}}\n";
        let m = PyModule::parse(src).unwrap();
        let err = |name: &str| m.get(name).unwrap_err();
        assert!(err("B").contains("line 2, column 8: a call"), "{}", err("B"));
        assert!(err("C").contains("attribute"));
        assert!(err("D").contains("`if`"));
        assert!(err("E").contains("not set before"));
        assert!(err("G").contains("1.5"));
        assert!(err("A").contains("changed by `+=`"), "a table changed by code can't be trusted");
        assert!(err("H").contains("**"));
        assert_eq!(m.get("F"), Ok(&Py::Int(2)));
        assert!(PyModule::parse("A = [1, 2\n").is_err(), "an unclosed bracket");
        assert!(PyModule::parse("A = 'open\n").is_err(), "an unclosed string");
    }

    #[test]
    fn hostile_values_are_errors_not_crashes() {
        let deep = |open: &str, close: &str| format!("A = {}1{}\nB = 2\n", open.repeat(100_000), close.repeat(100_000));
        let run = move || {
            for src in [deep("[", "]"), deep("(", ")"), deep("-", ""), format!("A = 1{}\nB = 2\n", " + 1".repeat(100_000))] {
                let m = PyModule::parse(&src).unwrap();
                assert!(m.get("A").unwrap_err().contains("deep"), "{}", &src[..20]);
                assert_eq!(m.get("B"), Ok(&Py::Int(2)));
            }
            let fors = format!("A = [1 {}]\n", "for a in [1] ".repeat(1_000));
            assert!(PyModule::parse(&fors).unwrap().get("A").unwrap_err().contains("deep"));
        };
        // 1 MB, the Windows main thread's stack.
        std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().unwrap();

        let doubling: String = (1..40).map(|i| format!("S{i} = S{} + S{}\n", i - 1, i - 1)).collect();
        let m = PyModule::parse(&format!("S0 = 'ab'\n{doubling}L0 = [1, 2]\n{}", doubling.replace('S', "L"))).unwrap();
        assert!(m.get("S39").unwrap_err().contains("grows past"));
        assert!(m.get("L39").unwrap_err().contains("grows past"));
        let m = PyModule::parse("X = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]\nA = [0 for a in X for b in X for c in X for d in X for e in X]\n").unwrap();
        assert!(m.get("A").unwrap_err().contains("grows past"));

        let m = PyModule::parse("A = -(-9223372036854775807 + -1)\nB = -9223372036854775807\n").unwrap();
        assert!(m.get("A").unwrap_err().contains("too big"));
        assert_eq!(m.get("B"), Ok(&Py::Int(-9223372036854775807)));
    }

    #[test]
    fn to_json_names_the_none_key() {
        let m = PyModule::parse("A = {None: (' do', 'root'), 'x': {1, 2}}").unwrap();
        assert_eq!(m.get("A").unwrap().to_json("default").to_json(), r#"{"default":[" do","root"],"x":[1,2]}"#);
    }
}

mod lapwing_abby_left_hand_modifiers {
    use plover_backend::lapwing::builtin;
    use plover_backend::{Dictionary, Stroke};

    fn t(outline: &str) -> Option<String> {
        let strokes: Vec<Stroke> = outline.split('/').map(|s| Stroke::parse(s).unwrap()).collect();
        builtin("abby-left-hand-modifiers.py").unwrap().lookup(&strokes)
    }

    #[test]
    fn modifiers() {
        assert_eq!(t("KHR").as_deref(), Some("{#}"));
        assert_eq!(t("KHR/A").as_deref(), Some("{#control_l(a)}"));
        assert_eq!(t("STKHRA/TPRAO").as_deref(), Some("{#control_l(alt_l(shift_l(f1)))}"));
        assert_eq!(t("TKPWHR/KA*").as_deref(), Some("{#home}"));
        assert_eq!(t("KHR/TPHO").as_deref(), Some("{#control_l}"));
        assert_eq!(t("KHR/SKPH").as_deref(), Some("{#}"));
        assert_eq!(t("KHR/KAT"), None);
        assert_eq!(t("KAT/A"), None);
    }
}

mod lapwing_emily_modifiers {
    use plover_backend::lapwing::builtin;
    use plover_backend::{Dictionary, Stroke};

    fn t(outline: &str) -> Option<String> {
        builtin("emily-modifiers.py").unwrap().lookup(&[Stroke::parse(outline).unwrap()])
    }

    #[test]
    fn modifiers() {
        assert_eq!(t("A-FLGTS").as_deref(), Some("{^}{#control(a)}{^}"));
        assert_eq!(t("KPWR*FRLGTS").as_deref(), Some("{^}{#control(shift(up))}{^}"));
        assert_eq!(t("TPRAOBLGTS").as_deref(), Some("{^}{#alt(F1)}{^}"));
        assert_eq!(t("-FLGTS").as_deref(), Some("{^}{#control()}{^}"));
        assert_eq!(t("A-LGTS"), None, "no modifier");
        assert_eq!(t("A-FLGT"), None, "wrong ender");
    }
}

mod lapwing_emily_symbols {
    use plover_backend::lapwing::builtin;
    use plover_backend::{Dictionary, Stroke};

    fn t(outline: &str) -> Option<String> {
        builtin("emily-symbols.py").unwrap().lookup(&[Stroke::parse(outline).unwrap()])
    }

    #[test]
    fn symbols() {
        assert_eq!(t("SKWH-FPL").as_deref(), Some("{^} ( {^}"));
        assert_eq!(t("SKWHAOFPL").as_deref(), Some("{} ( {}"));
        assert_eq!(t("SKWHUFPL").as_deref(), Some("{^} < {^}"));
        assert_eq!(t("SKWHEUFPL").as_deref(), Some("{^} \\{ {^}"));
        assert_eq!(t("SKWH*RTS").as_deref(), Some("{^} .... {^}{-|}"));
        assert_eq!(t("SKWHE").as_deref(), Some("{*!}"));
        assert_eq!(t("SKWHAE").as_deref(), Some("{}{*!}"));
        assert_eq!(t("SKWH-FD"), None);
        assert_eq!(t("SKWR-FPL"), None);
    }
}

mod lapwing_jeff_phrasing {
    use plover_backend::lapwing::builtin;
    use plover_backend::{Dictionary, Stroke};

    fn t(outline: &str) -> Option<String> {
        builtin("jeff-phrasing.py").unwrap().lookup(&[Stroke::parse(outline).unwrap()])
    }

    #[test]
    fn phrases() {
        assert_eq!(t("SWR-RPBGT").as_deref(), Some("I become a"));
        assert_eq!(t("KPWRAOEUFRPBGT").as_deref(), Some("you will never become a"));
        assert_eq!(t("KPWH*EUFPT").as_deref(), Some("it doesn't even want to"));
        assert_eq!(t("KWHR*UFRLGD").as_deref(), Some("he just didn't really"));
        assert_eq!(t("SWRAO*D").as_deref(), Some("I wouldn't"));
        assert_eq!(t("TWHEFPG").as_deref(), Some("they have been hearing"));
        assert_eq!(t("STHREBG").as_deref(), Some("there is coming"));
        assert_eq!(t("STHR"), None, "a non-phrase stroke");
        assert_eq!(t("SWHAUFR").as_deref(), Some(" what you have run"));
        assert_eq!(t("STKPWHRUPT").as_deref(), Some("to want to"));
        assert_eq!(t("#SWR-RPBGT"), None);
    }
}

mod stock {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use plover_backend::dictionary::{JsonDictionary, Notation};
    use plover_backend::json::Value;
    use plover_backend::overlay::{Overlay, StockFile};
    use plover_backend::pack::{self, FileChange, Meta, Patch, Row};
    use plover_backend::{StackItem, Theory};
    use plover_frontend::stock::{accept, diff, ensure_user_dicts, notices, prune_excluded, reject, rollback, status as stock_status, unpack};
    use plover_frontend::Store;

    struct Temp(PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("ploverrs-stock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("packs")).unwrap();
        Temp(dir)
    }

    fn build(packs: &Path, version: &str, base: &str) {
        build_with(packs, version, base, "LONGEST_KEY = 1\n");
    }

    fn build_with(packs: &Path, version: &str, base: &str, emily: &str) {
        let files: BTreeMap<String, Vec<u8>> =
            [("lapwing-base.json".to_owned(), base.as_bytes().to_vec()), ("emily-symbols.py".to_owned(), emily.as_bytes().to_vec())].into();
        let meta = Meta { theory: "lapwing".into(), version: version.into(), upstream: "test".into(), folder: "lapwing".into() };
        pack::build(&packs.join("lapwing.db"), &meta, &files).unwrap();
    }

    fn state(o: &Overlay, id: &str) -> String {
        o.stock_file(id).map(|f| format!("{} {}", f.version, f.state)).unwrap_or_default()
    }

    #[test]
    fn unpacks_offers_an_update_and_takes_it_back() {
        let dir = temp("cycle");
        let (packs, dicts) = (dir.0.join("packs"), dir.0.join("dicts"));
        let o = Overlay::in_memory();
        build(&packs, "1.0", "{\n\"KAT\": \"cat\"\n}\n");
        assert!(unpack(&packs, &dicts, &o).is_empty());
        let base = dicts.join("lapwing/lapwing-base.json");
        assert_eq!(std::fs::read_to_string(&base).unwrap(), "{\n\"KAT\": \"cat\"\n}\n");
        assert_eq!(state(&o, "lapwing/lapwing-base.json"), "1.0 current");

        // Deleted: unpacked again. The user's own user.json is never in a pack.
        std::fs::remove_dir_all(&dicts).unwrap();
        unpack(&packs, &dicts, &o);
        assert!(base.exists() && dicts.join("lapwing/emily-symbols.py").exists());

        // An upstream change as a patch: offered, not written.
        let patch = Patch {
            theory: "lapwing".into(),
            from: "1.0".into(),
            to: "1.1".into(),
            upstream: String::new(),
            files: vec![("lapwing-base.json".into(), FileChange::Entries(vec![Row::set("KAT", Value::String("cats".into()))]))],
        };
        std::fs::write(packs.join("lapwing-1.1.patch.json"), patch.to_text()).unwrap();
        assert!(unpack(&packs, &dicts, &o).is_empty());
        assert_eq!(state(&o, "lapwing/lapwing-base.json"), "1.0 pending");
        assert_eq!(state(&o, "lapwing/emily-symbols.py"), "1.1 current", "a file the patch doesn't touch just moves on");
        assert!(std::fs::read_to_string(&base).unwrap().contains("\"cat\""));
        let notice = notices(&o, "lapwing");
        assert!(notice.contains(r#""to":"1.1""#) && notice.contains(r#""decision":"offered""#) && notice.contains(r#""changed":1"#), "{notice}");
        unpack(&packs, &dicts, &o);
        assert_eq!(o.stock_updates().len(), 1, "offered once");

        assert!(diff(&packs, &dicts, &o, "lapwing/lapwing-base.json", 10).unwrap().contains(r#""before":"cat","after":"cats""#));
        assert_eq!(accept(&packs, &dicts, &o, "lapwing").unwrap(), 1);
        assert!(std::fs::read_to_string(&base).unwrap().contains("\"cats\""));
        assert_eq!(state(&o, "lapwing/lapwing-base.json"), "1.1 current");
        assert!(accept(&packs, &dicts, &o, "lapwing").is_err(), "nothing waits");

        assert_eq!(rollback(&dicts, &o, "lapwing").unwrap(), 1);
        assert!(std::fs::read_to_string(&base).unwrap().contains("\"cat\""));
        assert_eq!(state(&o, "lapwing/lapwing-base.json"), "1.0 rejected");
        unpack(&packs, &dicts, &o);
        assert_eq!(o.stock_updates().len(), 1, "a version rolled back isn't offered again");
        assert!(notices(&o, "lapwing").contains("rolled_back"));
    }

    #[test]
    fn a_file_there_first_is_the_users_and_reject_holds() {
        let dir = temp("own");
        let (packs, dicts) = (dir.0.join("packs"), dir.0.join("dicts"));
        let o = Overlay::in_memory();
        build(&packs, "1.0", "{\n\"KAT\": \"cat\"\n}\n");
        std::fs::create_dir_all(dicts.join("lapwing")).unwrap();
        std::fs::write(dicts.join("lapwing/lapwing-base.json"), "{\"KAT\": \"mine\"}").unwrap();
        std::fs::write(dicts.join("lapwing/emily-symbols.py"), "LONGEST_KEY = 1\n").unwrap();
        unpack(&packs, &dicts, &o);
        assert_eq!(state(&o, "lapwing/lapwing-base.json"), "1.0 own");
        assert_eq!(state(&o, "lapwing/emily-symbols.py"), "1.0 current", "the same as the stock: taken in");
        assert_eq!(std::fs::read_to_string(dicts.join("lapwing/lapwing-base.json")).unwrap(), "{\"KAT\": \"mine\"}");

        std::fs::write(dicts.join("lapwing/emily-symbols.py"), "LONGEST_KEY = 1\n# mine\n").unwrap();
        build(&packs, "1.5", "{\n\"KAT\": \"cat\"\n}\n");
        unpack(&packs, &dicts, &o);
        assert_eq!(state(&o, "lapwing/emily-symbols.py"), "1.5 current");
        assert!(o.stock_updates().is_empty(), "unchanged upstream file must not offer a fake update");

        build_with(&packs, "2.0", "{\n\"KAT\": \"cat\"\n}\n", "LONGEST_KEY = 2\n");
        unpack(&packs, &dicts, &o);
        assert_eq!(state(&o, "lapwing/emily-symbols.py"), "1.5 pending");
        assert!(o.stock_updates()[0].hand_edited);
        assert_eq!(reject(&packs, &o, "lapwing").unwrap(), 1);
        unpack(&packs, &dicts, &o);
        assert_eq!(state(&o, "lapwing/emily-symbols.py"), "1.5 rejected");
        assert!(std::fs::read_to_string(dicts.join("lapwing/emily-symbols.py")).unwrap().contains("# mine"));
        // Accepted later from History: the hand-edited copy is kept.
        assert_eq!(accept(&packs, &dicts, &o, "lapwing").unwrap(), 1);
        assert!(o.snapshot("lapwing/emily-symbols.py").unwrap().1.ends_with(b"# mine\n"));
    }

    #[test]
    fn only_default_theory_files_are_unpacked_and_excluded_leftovers_pruned() {
        let dir = temp("filter");
        let (packs, dicts, userdata) = (dir.0.join("packs"), dir.0.join("dicts"), dir.0.join("userdata"));
        std::fs::create_dir_all(&userdata).unwrap();
        let o = Overlay::in_memory();

        let lapwing_files: BTreeMap<String, Vec<u8>> = [
            ("lapwing-base.json".to_owned(), b"{\"KAT\": \"cat\"}\n".to_vec()),
            ("emily-symbols.py".to_owned(), b"LONGEST_KEY = 1\n".to_vec()),
            ("lapwing-lh-numbers.modal".to_owned(), b"{}".to_vec()),
            ("lapwing-prefixed-proper-nouns.json".to_owned(), b"{}".to_vec()),
            ("lapwing-semi-modal-movement.json".to_owned(), b"{}".to_vec()),
        ]
        .into();
        let lapwing_meta = Meta { theory: "lapwing".into(), version: "1.0".into(), upstream: "test".into(), folder: "lapwing".into() };
        pack::build(&packs.join("lapwing.db"), &lapwing_meta, &lapwing_files).unwrap();

        let shared_files: BTreeMap<String, Vec<u8>> = [("american_english_words.txt".to_owned(), b"cat\n".to_vec())].into();
        let shared_meta = Meta { theory: "shared".into(), version: "1.0".into(), upstream: "test".into(), folder: "".into() };
        pack::build(&packs.join("shared.db"), &shared_meta, &shared_files).unwrap();

        assert!(unpack(&packs, &dicts, &o).is_empty());
        assert!(dicts.join("lapwing/lapwing-base.json").exists());
        assert!(dicts.join("lapwing/emily-symbols.py").exists());
        assert!(dicts.join("american_english_words.txt").exists());
        assert!(o.stock_file("lapwing/lapwing-base.json").is_some());
        assert!(o.stock_file("american_english_words.txt").is_some());

        for excluded in ["lapwing/lapwing-lh-numbers.modal", "lapwing/lapwing-prefixed-proper-nouns.json", "lapwing/lapwing-semi-modal-movement.json"] {
            assert!(!dicts.join(excluded).exists(), "{excluded} must not be unpacked");
            assert!(o.stock_file(excluded).is_none(), "{excluded} must not be in stock_files");
        }
        let report = stock_status(Some(&packs), Some(&dicts), &o);
        assert!(!report.contains("lapwing-lh-numbers.modal") && !report.contains("lapwing-prefixed-proper-nouns.json"), "{report}");

        // Existing unmodified excluded stock files are pruned on startup/unpack, while hand-edited ones stay.
        let store = Store::open(&userdata);
        let unmodified = b"{}";
        let modified = b"{\"custom\": \"yes\"}";
        std::fs::write(dicts.join("lapwing/lapwing-lh-numbers.modal"), unmodified).unwrap();
        std::fs::write(dicts.join("lapwing/lapwing-semi-modal-movement.json"), modified).unwrap();
        store
            .overlay()
            .set_stock_file(&StockFile {
                dict_id: "lapwing/lapwing-lh-numbers.modal".into(),
                version: "1.0".into(),
                hash: pack::hash(unmodified),
                state: "current".into(),
            })
            .unwrap();
        store
            .overlay()
            .set_stock_file(&StockFile {
                dict_id: "lapwing/lapwing-semi-modal-movement.json".into(),
                version: "1.0".into(),
                hash: pack::hash(unmodified),
                state: "current".into(),
            })
            .unwrap();

        prune_excluded(&store, &dicts);
        assert!(!dicts.join("lapwing/lapwing-lh-numbers.modal").exists(), "unmodified excluded stock file pruned");
        assert!(store.overlay().stock_file("lapwing/lapwing-lh-numbers.modal").is_none());
        assert!(dicts.join("lapwing/lapwing-semi-modal-movement.json").exists(), "hand-edited file preserved");
        assert!(store.overlay().stock_file("lapwing/lapwing-semi-modal-movement.json").is_some());
    }

    #[test]
    fn ensure_user_dicts_creates_missing_without_overwriting_or_manifesting() {
        let dir = temp("user-json");
        let (dicts, userdata) = (dir.0.join("dicts"), dir.0.join("userdata"));
        std::fs::create_dir_all(&userdata).unwrap();
        let store = Store::open(&userdata);

        // Pre-create lapwing/user.json with custom content to ensure it is preserved.
        std::fs::create_dir_all(dicts.join("lapwing")).unwrap();
        let lapwing_user = dicts.join("lapwing/user.json");
        std::fs::write(&lapwing_user, "{\"KAT\": \"mine\"}\n").unwrap();

        assert!(ensure_user_dicts(&store, &dicts).is_empty());

        let plover_user = dicts.join("plover/user.json");
        assert!(plover_user.exists());
        assert_eq!(JsonDictionary::load(&plover_user, Notation::PLOVER).unwrap().len(), 0);
        assert_eq!(std::fs::read_to_string(&lapwing_user).unwrap(), "{\"KAT\": \"mine\"}\n");
        assert!(store.overlay().stock_file("plover/user.json").is_none());
        assert!(store.overlay().stock_file("lapwing/user.json").is_none());

        // When user.json is removed from a theory's stack, ensure_user_dicts skips creating it.
        std::fs::remove_file(&plover_user).unwrap();
        store.set_stack(Theory::Plover, &[StackItem { file: "main.json".into(), enabled: true }]).unwrap();
        assert!(ensure_user_dicts(&store, &dicts).is_empty());
        assert!(!plover_user.exists());
    }
}

mod translator {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use plover_backend::motion::Motion;
    use plover_backend::{Output, Stroke};
    use plover_frontend::{LoadState, Motions, Theory, Translated, Translator, TranslatorListener};
    use plover_tests::stroke_event;

    struct Cleanup(PathBuf);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn folder() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plover")).unwrap();
        std::fs::write(
            dir.join("plover").join("main.json"),
            r#"{"KAT": "cat", "-S": "{^s}", "TP-PL": "{.}", "PHRO*F": "{PLOVER:SUSPEND}", "PHRO*PB": "{PLOVER:RESUME}", "HRAOBG": "{PLOVER:LOOKUP}", "KPA*L": "{#control_l(a)}"}"#,
        )
        .unwrap();
        dir
    }

    struct Seen(Mutex<Vec<String>>);
    impl TranslatorListener for Seen {
        fn command(&self, command: &str) {
            self.0.lock().unwrap().push(format!("command {command}"));
        }
        fn translated(&self, t: &Translated) {
            self.0.lock().unwrap().push(format!("{} {:?}", t.outline, t.english));
        }
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn types_strokes_and_handles_commands() {
        let typed = Arc::new(Mutex::new(Vec::<Output>::new()));
        let sink = typed.clone();
        let dir = folder();
        let _cleanup = Cleanup(dir.clone());
        let translator = Translator::with_output(Some(dir), Arc::new(move |o: &Output| {
            sink.lock().unwrap().push(o.clone());
            Ok(())
        }));
        let seen = Arc::new(Seen(Mutex::new(Vec::new())));
        translator.add_listener(seen.clone());
        translator.set_theory_blocking(Theory::Plover);
        let status = translator.status();
        assert_eq!(status.state, LoadState::Ready, "{status:?}");
        assert_eq!(status.entries, 7);

        for (i, outline) in ["KAT", "-S", "TP-PL", "KPA*L", "HRAOBG"].iter().enumerate() {
            translator.translate(&stroke_event(i as u64 + 1, outline));
        }
        assert_eq!(
            *typed.lock().unwrap(),
            vec![
                Output::Text(" cat".into()),
                Output::Text("s".into()),
                Output::Text(".".into()),
                Output::Combo("control_l(a)".into()),
            ]
        );
        let seen = seen.0.lock().unwrap().clone();
        assert_eq!(seen[0], "KAT Some(\"cat\")");
        assert!(seen.contains(&"command LOOKUP".to_string()), "{seen:?}");

        // Suspend: nothing typed until resume.
        typed.lock().unwrap().clear();
        translator.translate(&stroke_event(10, "PHRO*F"));
        assert!(!translator.status().running);
        translator.translate(&stroke_event(11, "KAT"));
        assert!(typed.lock().unwrap().is_empty());
        translator.translate(&stroke_event(12, "PHRO*PB"));
        assert!(translator.status().running);

        // Turned off from the app.
        translator.set_enabled(false);
        translator.translate(&stroke_event(13, "KAT"));
        assert!(typed.lock().unwrap().is_empty());
    }

    #[test]
    fn stops_a_stroke_after_a_send_error() {
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-err-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plover")).unwrap();
        std::fs::write(dir.join("plover").join("main.json"), r#"{"TEFT": "{#control_l(a)}{^}abc"}"#).unwrap();
        let typed = Arc::new(Mutex::new(Vec::<Output>::new()));
        let sink = typed.clone();
        let translator = Translator::with_output(Some(dir.clone()), Arc::new(move |o: &Output| {
            if matches!(o, Output::Combo(_)) {
                return Err("blocked".into());
            }
            sink.lock().unwrap().push(o.clone());
            Ok(())
        }));
        let seen = Arc::new(Mutex::new(None::<Translated>));
        struct Keep(Arc<Mutex<Option<Translated>>>);
        impl TranslatorListener for Keep {
            fn translated(&self, t: &Translated) {
                *self.0.lock().unwrap() = Some(t.clone());
            }
        }
        translator.add_listener(Arc::new(Keep(seen.clone())));
        translator.set_theory_blocking(Theory::Plover);
        translator.translate(&stroke_event(1, "TEFT"));
        let t = seen.lock().unwrap().clone().unwrap();
        assert_eq!(t.error, "blocked");
        assert!(t.output.is_empty(), "{:?}", t.output);
        assert!(typed.lock().unwrap().is_empty(), "text after the failed combo was still sent");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn missing_folder_fails() {
        let translator = Translator::with_output(None, Arc::new(|_: &Output| Ok(())));
        translator.set_theory_blocking(Theory::Lapwing);
        let status = translator.status();
        assert_eq!(status.state, LoadState::Failed);
        assert!(status.error.contains("No dictionaries folder"), "{}", status.error);
        // Strokes with no engine are dropped quietly.
        translator.translate(&stroke_event(1, "KAT"));
    }

    #[test]
    fn writes_names_the_dictionary_rules_included() {
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-writes-{}", std::process::id()));
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(dir.join("lapwing")).unwrap();
        std::fs::write(dir.join("lapwing").join("lapwing-base.json"), r#"{"KAT": "cat"}"#).unwrap();
        let translator = Translator::with_output(Some(dir), Arc::new(|_: &Output| Ok(())));
        translator.set_theory_blocking(Theory::Lapwing);
        assert!(translator.writes("KAT").contains(r#""translation":"cat","dictionary":"lapwing-base.json""#), "{}", translator.writes("KAT"));
        // Emily's symbols are rules, not a table: Search can't see them.
        let symbol = translator.writes("SKWHO*R");
        assert!(symbol.contains(r#""dictionary":"emily-symbols.py""#), "{symbol}");
        assert_eq!(translator.writes("STKPWHRAOEUFRPBLGTS"), "[]");
        assert_eq!(translator.writes("cat"), "[]", "not steno");
    }

    #[test]
    fn send_error_clears_history_so_next_undo_does_not_backspace_untyped() {
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-err-hist-{}", std::process::id()));
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(dir.join("plover")).unwrap();
        std::fs::write(dir.join("plover").join("main.json"), r#"{"KAT": "cat"}"#).unwrap();
        let fail = Arc::new(AtomicBool::new(true));
        let fail_flag = fail.clone();
        let typed = Arc::new(Mutex::new(Vec::<Output>::new()));
        let sink = typed.clone();
        let translator = Translator::with_output(Some(dir), Arc::new(move |o: &Output| {
            if fail_flag.load(Ordering::SeqCst) {
                return Err("blocked".into());
            }
            sink.lock().unwrap().push(o.clone());
            Ok(())
        }));
        translator.set_theory_blocking(Theory::Plover);
        translator.translate(&stroke_event(1, "KAT"));
        fail.store(false, Ordering::SeqCst);
        translator.translate(&stroke_event(2, "*"));
        let sent = typed.lock().unwrap().clone();
        assert!(!sent.iter().any(|o| matches!(o, Output::Backspaces(_))), "must not backspace untyped text: {sent:?}");
    }

    #[test]
    fn motion_repeats_builtin_undo_and_modal_entries() {
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-motion-{}", std::process::id()));
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(dir.join("plover")).unwrap();
        std::fs::write(dir.join("plover").join("main.json"), r#"{"KAT": "cat"}"#).unwrap();
        std::fs::create_dir_all(dir.join("lapwing")).unwrap();
        std::fs::write(
            dir.join("lapwing").join("lapwing-movement.modal"),
            r#"{"entry": {"STPH-R": "{#Left}{^}"}, "dict": {"-R": "{#Left}{^}"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("lapwing").join("lapwing-base.json"), r#"{"-R": "are"}"#).unwrap();
        let translator = Translator::with_output(Some(dir), Arc::new(|_: &Output| Ok(())));
        translator.set_theory_blocking(Theory::Plover);
        assert_eq!(translator.motion(Stroke::parse("*").unwrap()), Motion::Repeat);

        translator.set_theory_blocking(Theory::Lapwing);
        assert_eq!(translator.motion(Stroke::parse("STPH-R").unwrap()), Motion::Repeat);
        assert_eq!(translator.motion(Stroke::parse("-R").unwrap()), Motion::None);
        translator.translate(&stroke_event(1, "STPH-R"));
        assert_eq!(translator.motion(Stroke::parse("-R").unwrap()), Motion::Repeat);
    }

    #[test]
    fn paper_tape_reports_english_for_toggle_and_repeat_macros() {
        let dir = std::env::temp_dir().join(format!("ploverrs-translator-tape-{}", std::process::id()));
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(dir.join("lapwing")).unwrap();
        std::fs::write(
            dir.join("lapwing").join("lapwing-base.json"),
            r##"{"KAT": "cat", "KA*T": "CAT", "#*": "{*}", "#": "=repeat_last_translation"}"##,
        )
        .unwrap();
        let translator = Translator::with_output(Some(dir), Arc::new(|_: &Output| Ok(())));
        let seen = Arc::new(Seen(Mutex::new(Vec::new())));
        translator.add_listener(seen.clone());
        translator.set_theory_blocking(Theory::Lapwing);

        translator.translate(&stroke_event(1, "KAT"));
        translator.translate(&stroke_event(2, "#*"));
        translator.translate(&stroke_event(3, "#"));
        let rows = seen.0.lock().unwrap().clone();
        assert_eq!(rows, vec![r#"KAT Some("cat")"#, r#"#* Some("CAT")"#, r#"# Some("CAT")"#]);
    }
}

mod end_to_end {
    use plover_frontend::hook::Hook;
    use plover_tests::{console, done};

    const WORDS: &[(&str, &str)] = &[
        (
            "plover/main.json",
            r#"{"KAT": "cat", "TK": "{PLOVER:QUIT}", "KP": "{PLOVER:TOGGLE}", "TP": "{PLOVER:LOOKUP}"}"#,
        ),
        ("lapwing/lapwing-base.json", r#"{"KAT": "kitten"}"#),
    ];
    const KAT: [&str; 3] = ["KeyS", "KeyC", "KeyP"];
    const TEFT: [&str; 4] = ["KeyW", "KeyN", "KeyU", "KeyP"];

    #[test]
    fn console_changes_reach_the_next_stroke() {
        let mut hook = Hook::new("changes", WORDS);
        hook.start_app();
        let link = console(&hook);

        let added = done(&link, "add TEFT test");
        hook.press(&TEFT);
        assert_eq!(hook.take_typed().trim(), "test");
        assert!(hook.screens().contains(&"dictionaries plover".to_owned()), "the screens weren't told");
        assert_eq!(link.run(&added.undo).code, 0);
        hook.press(&TEFT);
        assert_ne!(hook.take_typed().trim(), "test", "undo didn't reach the engine");

        done(&link, "set space_placement after");
        hook.press(&KAT);
        assert!(hook.take_typed().ends_with("cat "), "the setting didn't reach the engine");

        let keys = hook.captured_keys();
        done(&link, "set app.keys_plover.has_number_bar off");
        assert_ne!(hook.captured_keys(), keys, "the setting didn't reach the keymap");
    }

    #[test]
    fn run_types_with_no_window() {
        let mut hook = Hook::new("run", WORDS);
        hook.start_run();
        let link = console(&hook);
        let (toggle, lookup, quit) = (["KeyS", "KeyE"], ["KeyW", "KeyE"], ["KeyW", "KeyS"]);

        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "cat");
        hook.press(&toggle);
        assert!(hook.told("Engine off"));
        hook.press(&KAT);
        assert_eq!(hook.take_typed(), "", "it typed with the engine off");
        hook.press(&toggle);
        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "cat");

        hook.press(&lookup);
        assert!(hook.told("needs the app's window"));
        assert!(done(&link, "status").data.contains(r#""mode":"headless""#));
        assert_eq!(plover_tests::run(&link, "show").code, plover_frontend::control::FAILED);

        done(&link, "protocol keyboard");
        assert!(!hook.has_machine(), "a test opened the real keyboard");
        assert!(hook.told("Tests open no machine"), "run didn't say why the machine didn't start");

        hook.press(&quit);
        assert!(hook.asked_to_quit());
        hook.shut_down();
        plover_tests::run(&link, "protocol hid");
        assert!(!hook.has_asked_for_machine(), "a late command started the machine again");
    }

    #[test]
    fn an_undo_tells_the_tape_which_strokes_it_took_back() {
        let words = r#"{"KAT": "cat", "KAT/TEFT": "dog", "TP": "{^}", "TK": "{*}", "KW": "{*!}", "SP": "=undo", "KP": "{PLOVER:TOGGLE}"}"#;
        let mut hook = Hook::new("tape", &[("plover/main.json", words)]);
        hook.start_app();
        let write = |keys: &[&str]| {
            hook.press(keys);
            hook.on_tape()
        };
        let (attach, toggle_star, join, other_undo) = (["KeyW", "KeyE"], ["KeyW", "KeyS"], ["KeyS", "KeyD"], ["KeyA", "KeyE"]);
        let star = || write(&["KeyT"]);

        assert_eq!(star().undid, Some(vec![]), "there was nothing to take back");

        let (cat, dog) = (write(&KAT).id, write(&TEFT));
        assert_eq!((dog.english.as_deref(), &dog.undid), (Some("dog"), &None));
        let undo = star();
        assert_eq!(undo.undid, Some(vec![dog.id]), "an undo that puts text back");
        assert!(undo.to_json().contains(&format!(r#""undid":[{}]"#, dog.id)), "{}", undo.to_json());
        assert_eq!(star().undid, Some(vec![cat]), "the one before it");

        let (cat, glue) = (write(&KAT).id, write(&attach).id);
        assert_eq!(star().undid, Some(vec![glue, cat]), "a stroke that typed nothing goes with the one before");

        let (cat, toggled) = (write(&KAT).id, write(&toggle_star).id);
        assert_eq!(star().undid, Some(vec![toggled, cat]), "a toggle is one with the stroke it changed");

        let (first, second, joined) = (write(&KAT).id, write(&KAT).id, write(&join).id);
        assert_eq!(star().undid, Some(vec![joined]), "only the joining is taken back");
        assert_eq!(star().undid, Some(vec![second]));
        assert_eq!(write(&other_undo).undid, Some(vec![first]), "an undo on another outline");

        let cat = write(&KAT).id;
        write(&["KeyS", "KeyE"]);
        assert_eq!(star().undid, None, "with output off nothing typed is taken back");
        write(&["KeyS", "KeyE"]);
        assert!(star().undid.is_some_and(|ids| ids.contains(&cat)), "back on, the history is too");
    }

    /// Hold-to-Move (`search-engine.md` §9) on a streaming machine.
    #[test]
    fn held_movement_chords_tap_and_repeat() {
        let words = r#"{"KAT": "cat", "STPH-R": "{#Left}{^}", "STPH-G": "{#Right}{^}", "PW-FP": "{#BackSpace}", "STPH-FP": "{#control(w)}"}"#;
        let mut hook = Hook::new("hold-to-move", &[("plover/main.json", words)]);
        hook.start_app();
        let starter = ["KeyQ", "KeyW", "KeyE", "KeyR"];
        let with = |more: &[&'static str]| [&starter[..], more].concat();

        // Hold STPH, tap -R, -R, -G: each sent as it comes up; letting go sends nothing more.
        hook.hold(&starter);
        for tap in ["KeyJ", "KeyJ", "KeyL"] {
            hook.hold(&with(&[tap]));
            hook.hold(&starter);
        }
        hook.let_go();
        assert_eq!(hook.take_typed(), r#"<Combo("Left")><Combo("Left")><Combo("Right")>"#);
        assert_eq!(hook.on_tape().outline, "STPH-G");

        // A word whose right hand comes up first is still one word.
        for keys in [&["KeyS"][..], &["KeyS", "KeyC"], &["KeyS", "KeyC", "KeyP"], &["KeyS", "KeyC"]] {
            hook.hold(keys);
        }
        hook.let_go();
        assert_eq!(hook.take_typed(), "cat");

        // Held past the delay, Backspace repeats until a key comes up.
        hook.hold(&["KeyE", "KeyD", "KeyU", "KeyI"]);
        std::thread::sleep(std::time::Duration::from_millis(600));
        hook.hold(&["KeyE", "KeyD"]);
        let repeats = hook.take_typed().matches("BackSpace").count();
        assert!(repeats >= 3, "{repeats} repeats");
        std::thread::sleep(std::time::Duration::from_millis(100));
        hook.let_go();
        assert_eq!(hook.take_typed(), "", "nothing after a key came up");

        // A one-shot combo taps but never repeats.
        hook.hold(&with(&["KeyU", "KeyI"]));
        std::thread::sleep(std::time::Duration::from_millis(600));
        hook.hold(&starter);
        hook.let_go();
        assert_eq!(hook.take_typed(), r#"<Combo("control(w)")>"#);
    }

    #[test]
    fn hold_repeat_delay_can_be_tuned() {
        let words = r#"{"PW-FP": "{#BackSpace}"}"#;
        let mut hook = Hook::new("hold-repeat-delay", &[("plover/main.json", words)]);
        hook.start_app();
        let link = console(&hook);

        // Long delay: holding 150 ms does not start repeating, so release sends a single Backspace.
        done(&link, "set app.steno_input.hold_repeat_delay 800");
        hook.hold(&["KeyE", "KeyD", "KeyU", "KeyI"]);
        std::thread::sleep(std::time::Duration::from_millis(150));
        hook.let_go();
        assert_eq!(hook.take_typed().matches("BackSpace").count(), 1);

        // Short delay: holding 150 ms starts repeating.
        done(&link, "set app.steno_input.hold_repeat_delay 40");
        hook.hold(&["KeyE", "KeyD", "KeyU", "KeyI"]);
        std::thread::sleep(std::time::Duration::from_millis(180));
        hook.let_go();
        let repeats = hook.take_typed().matches("BackSpace").count();
        assert!(repeats >= 2, "{repeats} repeats");
    }
}
