//! Catalog: Console screens.

mod help {
    use plover_frontend::control::help_table;
    use plover_frontend::reader::{self, Value};

    #[test]
    fn help_is_data_for_json() {
        let reply = help_table();
        assert_eq!(reply.code, 0);
        assert!(matches!(reader::parse(&reply.data), Ok(Value::Array(_))), "{}", reply.data);
    }
}

mod end_to_end {
    use plover_console::hook::after_typing;
    use plover_frontend::hook::Hook;
    use plover_frontend::Theory;
    use plover_tests::{console, done};

    const WORDS: &[(&str, &str)] = &[
        (
            "plover/main.json",
            r#"{"KAT": "cat", "TK": "{PLOVER:QUIT}", "KP": "{PLOVER:TOGGLE}", "TP": "{PLOVER:LOOKUP}"}"#,
        ),
        ("lapwing/lapwing-base.json", r#"{"KAT": "kitten"}"#),
    ];

    #[test]
    fn the_vim_screen_controls_the_app() {
        let mut hook = Hook::new("screen", WORDS);
        hook.start_app();
        let link = console(&hook);
        let shown = after_typing(&link, &["/", "cat\n"]);
        assert!(shown.contains("KAT"), "{shown}");
        after_typing(&link, &[":", "theory lapwing\n"]);
        hook.wait_for(Theory::Lapwing);
    }

    #[test]
    fn the_setup_menu_configures_the_app() {
        let mut hook = Hook::new("setup", WORDS);
        hook.start_app();
        let link = console(&hook);
        let press = |keys: &[&str]| after_typing(&link, keys);
        let protocol = || done(&link, "set protocol").data;

        // Protocol, then its second choice.
        let shown = press(&["↓", "\n", "↓", "\n"]);
        assert!(protocol().contains("keyboard"), "{shown}");
        assert!(shown.contains("not connected"), "it didn't say the machine failed: {shown}");
        assert!(shown.contains("Arpeggiate"), "the machine's own option didn't appear: {shown}");
        assert!(!hook.has_machine(), "a test opened the real keyboard");

        // Gemini PR leads to its port.
        let shown = press(&["↓", "\n", "↓", "\n"]);
        assert!(protocol().contains("gemini-pr"), "{shown}");
        assert!(shown.contains("choose its serial port"), "{shown}");

        // Dictionaries come from the center, and Enter lists what one can do.
        let shown = press(&["G", "k", "k", "k", "k", "\n", "\n"]);
        assert!(shown.contains("Turn off") && shown.contains("Remove"), "{shown}");

        // The Keymap page: the number row, off.
        let keys = hook.captured_keys();
        let shown = press(&["G", "k", "k", "k", "k", "k", "\n", "\n", "↓", "\n"]);
        assert_ne!(hook.captured_keys(), keys, "the keymap didn't change: {shown}");

        press(&["\n", "↓", "\n"]);
        hook.wait_for(Theory::Lapwing);
    }
}
