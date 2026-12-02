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
    use plover_frontend::{Theory, WindowState};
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

    #[test]
    fn the_engine_options_configure_hold_layer_and_repeat_delay() {
        let mut hook = Hook::new("hold_layer", WORDS);
        hook.start_app();
        let link = console(&hook);
        let press = |keys: &[&str]| after_typing(&link, keys);

        // Open Engine options (6 steps up from Exit) and see MO (Hold layer) and Repeat delay.
        let shown = press(&["G", "k", "k", "k", "k", "k", "k", "\n"]);
        assert!(shown.contains("MO (Hold layer)"), "{shown}");
        assert!(shown.contains("Repeat delay"), "{shown}");
        assert!(shown.contains(" ms"), "{shown}");

        // Pick a Repeat delay preset (the bottom item in Engine options).
        let before = done(&link, "set hold_repeat_delay").data;
        let shown = press(&["G", "k", "k", "k", "k", "k", "k", "\n", "G", "\n", "k", "\n"]);
        assert_ne!(done(&link, "set hold_repeat_delay").data, before, "{shown}");

        // Turn MO (Hold layer) off: Repeat delay is hidden when hold_layer is off.
        let shown = press(&["G", "k", "k", "k", "k", "k", "k", "\n", "G", "k", "\n", "↓", "\n"]);
        assert!(done(&link, "set hold_layer").data.contains("false"), "{shown}");
        assert!(!shown.contains("Repeat delay"), "Repeat delay should hide when hold layer is off: {shown}");
    }

    #[test]
    fn the_app_and_tray_page_applies_profiles_and_shows_tray_state() {
        let mut hook = Hook::new("app_tray", WORDS);
        hook.start_app();
        let link = console(&hook);
        let press = |keys: &[&str]| after_typing(&link, keys);

        // Live tray/headless state shows in status JSON and the console header.
        hook.set_window_state(WindowState::TrayHeadless);
        let st = done(&link, "status");
        assert!(st.data.contains(r#""window":"tray_headless""#), "{}", st.data);
        let header = press(&[]);
        assert!(header.contains("tray · headless"), "{header}");

        // Open App & tray (7 steps up from Exit), open Profile (2nd item under Window), pick Tray headless (2nd choice).
        let shown = press(&["G", "k", "k", "k", "k", "k", "k", "k", "\n", "↓", "\n", "↓", "\n"]);
        assert!(shown.contains("Profile: Tray headless"), "{shown}");
        assert!(done(&link, "set startup_behavior").data.contains("tray_headless"));
        assert!(done(&link, "set app_mode").data.contains("headless"));
        assert!(done(&link, "set close_action").data.contains("tray"));
        assert!(done(&link, "set console_exit").data.contains("tray"));
    }
}
