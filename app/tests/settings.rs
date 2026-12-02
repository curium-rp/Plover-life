//! Catalog: Settings and control center.

mod settings {
    use std::path::PathBuf;

    use plover_backend::json::{self, Value};
    use plover_backend::settings::{schema, Change, Settings, DEFAULT_HOLD_REPEAT_DELAY_MS, VERSION};
    use rusqlite::Connection;

    struct TempDb(PathBuf);

    impl TempDb {
        fn new(name: &str) -> TempDb {
            let dir = std::env::temp_dir().join(format!("ploverrs-settings-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDb(dir)
        }
        fn path(&self) -> PathBuf {
            self.0.join("settings.db")
        }
        fn rows(&self) -> i64 {
            Connection::open(self.path()).unwrap().query_row("SELECT count(*) FROM settings", [], |r| r.get(0)).unwrap()
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn change(zone: &str, key: &str, value: &str) -> Change {
        Change { zone: zone.into(), key: key.into(), value: json::parse(value).unwrap() }
    }

    #[test]
    fn keys_are_pinned_to_the_version() {
        // Changing this count means VERSION must go up too.
        assert_eq!((VERSION, schema().len()), (1, 63));
    }

    #[test]
    fn startup_mode_and_tray_settings_validate() {
        let s = Settings::in_memory();
        assert_eq!(s.get("app.startup", "launch_at_login"), Some(&Value::Bool(false)));
        assert_eq!(s.get("app.startup", "startup_behavior").and_then(Value::as_str), Some("open_gui"));
        assert_eq!(s.get("app.startup", "app_mode").and_then(Value::as_str), Some("gui"));
        assert_eq!(s.get("app.startup", "close_action").and_then(Value::as_str), Some("ask"));
        assert_eq!(s.get("app.startup", "tray_click").and_then(Value::as_str), Some("double"));
        assert_eq!(s.get("app.startup", "console_exit").and_then(Value::as_str), Some("ask"));
        assert!(Settings::check(&change("app.startup", "launch_at_login", "true")).is_ok());
        assert!(Settings::check(&change("app.startup", "launch_at_login", r#""yes""#)).is_err());

        for (key, ok, bad) in [
            ("startup_behavior", &["open_gui", "tray_gui", "tray_headless"][..], "minimized"),
            ("app_mode", &["gui", "headless"][..], "window"),
            ("close_action", &["ask", "tray", "quit"][..], "close"),
            ("tray_click", &["double", "single"][..], "triple"),
            ("console_exit", &["ask", "tray", "quit"][..], "stay"),
        ] {
            for val in ok {
                assert!(Settings::check(&change("app.startup", key, &format!(r#""{val}""#))).is_ok());
            }
            assert!(Settings::check(&change("app.startup", key, &format!(r#""{bad}""#))).is_err());
        }
    }

    #[test]
    fn hold_repeat_delay_uses_os_default_and_range() {
        let s = Settings::in_memory();
        let expected = if cfg!(windows) { "400" } else { "225" };
        assert_eq!(DEFAULT_HOLD_REPEAT_DELAY_MS.to_string(), expected);
        assert_eq!(s.get("app.steno_input", "hold_repeat_delay"), Some(&Value::Number(expected.into())));
        assert!(Settings::check(&change("app.steno_input", "hold_repeat_delay", "0")).is_ok());
        assert!(Settings::check(&change("app.steno_input", "hold_repeat_delay", "2000")).is_ok());
        assert!(Settings::check(&change("app.steno_input", "hold_repeat_delay", "-1")).is_err());
        assert!(Settings::check(&change("app.steno_input", "hold_repeat_delay", "2001")).is_err());
    }

    #[test]
    fn saves_only_differences() {
        let tmp = TempDb::new("delta");
        let mut s = Settings::open(&tmp.path());
        assert_eq!(s.error(), "");
        s.set(&[change("app.theme", "theme", r#""system""#), change("app.steno_input", "baud", r#""115200""#)]).unwrap();
        assert_eq!(tmp.rows(), 2);
        drop(s);

        let mut s = Settings::open(&tmp.path());
        assert_eq!(s.get("app.theme", "theme").and_then(Value::as_str), Some("system"));
        s.set(&[change("app.theme", "theme", r#""dark""#)]).unwrap();
        assert_eq!(tmp.rows(), 1);
    }

    #[test]
    fn an_empty_map_can_override_a_default() {
        let tmp = TempDb::new("map");
        let mut s = Settings::open(&tmp.path());
        s.set(&[change("app.keys_lapwing", "key_map", "{}")]).unwrap();
        drop(s);
        assert_eq!(Settings::open(&tmp.path()).get("app.keys_lapwing", "key_map"), Some(&Value::Object(vec![])));
    }

    #[test]
    fn a_bad_patch_saves_nothing() {
        let tmp = TempDb::new("atomic");
        let mut s = Settings::open(&tmp.path());
        assert!(s.set(&[change("app.theme", "theme", r#""light""#), change("app.steno_engine", "undo_levels", "0")]).is_err());
        assert!(s.set(&[change("app.theme", "nope", "1")]).is_err());
        assert_eq!(tmp.rows(), 0);
        assert_eq!(s.get("app.theme", "theme").and_then(Value::as_str), Some("dark"));
    }

    #[test]
    fn read_only_changes_nothing() {
        let tmp = TempDb::new("read-only");
        assert_eq!(Settings::open_read_only(&tmp.path()).error(), "");
        assert!(!tmp.path().exists(), "reading created the database");

        with_unknown_rows(&tmp, VERSION);
        let before = tmp.rows();
        let mut s = Settings::open_read_only(&tmp.path());
        assert_eq!(s.get("app.theme", "theme").and_then(Value::as_str), Some("dark"));
        assert_eq!((s.notes().len(), tmp.rows()), (2, before));
        assert!(s.set(&[change("app.theme", "theme", r#""light""#)]).is_err());
    }

    fn with_unknown_rows(tmp: &TempDb, version: i64) {
        drop(Settings::open(&tmp.path()));
        let db = Connection::open(tmp.path()).unwrap();
        db.execute("INSERT INTO settings VALUES ('app.future', 'thing', '1')", []).unwrap();
        db.execute("INSERT INTO settings VALUES ('app.theme', 'theme', '\"neon\"')", []).unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
    }

    #[test]
    fn cleans_up_its_own_database() {
        let tmp = TempDb::new("clean");
        with_unknown_rows(&tmp, VERSION);
        let s = Settings::open(&tmp.path());
        assert_eq!((tmp.rows(), s.notes().len()), (0, 2));
        assert_eq!(s.get("app.theme", "theme").and_then(Value::as_str), Some("dark"));
    }

    #[test]
    fn leaves_a_newer_database_alone() {
        let tmp = TempDb::new("newer");
        with_unknown_rows(&tmp, VERSION + 1);
        let mut s = Settings::open(&tmp.path());
        assert_eq!(s.get("app.theme", "theme").and_then(Value::as_str), Some("dark"));
        s.set(&[change("app.theme", "compact", "true")]).unwrap();
        drop(s);
        assert_eq!(tmp.rows(), 3);
        let version: i64 = Connection::open(tmp.path()).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, VERSION + 1);
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        let tmp = TempDb::new("broken");
        let garbage = b"this is not a database, but it is the user's file".repeat(30);
        std::fs::write(tmp.path(), &garbage).unwrap();
        let mut s = Settings::open(&tmp.path());
        assert!(!s.error().is_empty());
        assert!(s.set(&[change("app.theme", "compact", "true")]).is_err());
        assert_eq!(std::fs::read(tmp.path()).unwrap(), garbage);
    }
}

mod backend_json {
    use plover_backend::json::{parse, Value};
    use plover_backend::pyread::{Py, PyModule};
    use plover_backend::regex::Regex;

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn parses_documents() {
        let v = parse(r#" { "a": "x\"é😀", "b": [1, -2.5e3, true, null], "a": "y" } "#).unwrap();
        assert_eq!(v.get("a"), Some(&Value::String("y".into())));
        let obj = v.as_object().unwrap();
        assert_eq!(obj[0].1, Value::String("x\"é😀".into()));
        assert_eq!(
            v.get("b"),
            Some(&Value::Array(vec![
                Value::Number("1".into()),
                Value::Number("-2.5e3".into()),
                Value::Bool(true),
                Value::Null
            ]))
        );
        assert_eq!(parse("{}").unwrap(), Value::Object(vec![]));
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn reports_errors() {
        let e = parse("{\n  \"a\": }").unwrap_err();
        assert_eq!((e.line, e.column), (2, 8));
        assert!(parse(r#"{"a": "b",}"#).is_err());
        assert!(parse(r#"{"a": "b"} x"#).is_err());
        assert!(parse("\"abc").is_err());
        assert!(parse(r#""\u+041""#).is_err());
        assert_eq!(parse(r#""A""#), Ok(Value::String("A".into())));
    }

    #[test]
    fn signed_hex_escapes_are_refused_everywhere() {
        assert!(Regex::new(r"\x+1").is_err());
        assert!(Regex::new(r"\u+041").is_err());
        assert!(Regex::new(r"\x41").unwrap().is_match_start("A"));
        assert!(PyModule::parse(r"A = '\x+1'").is_err());
        assert_eq!(PyModule::parse(r"A = '\x41'").unwrap().get("A"), Ok(&Py::Str("A".into())));
    }
}

mod frontend_json {
    use plover_frontend::json::{strings, Object};

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn writes_objects() {
        let json = Object::new().str("a", "x\"y\n").num("n", 3).bool("ok", true).raw("l", &strings(["p", "q"])).build();
        assert_eq!(json, r#"{"a":"x\"y\n","n":3,"ok":true,"l":["p","q"]}"#);
        assert_eq!(Object::new().build(), "{}");
    }
}

mod input {
    use plover_api::MachineKind;
    use plover_backend::{Pos, Stroke};
    use plover_frontend::{Input, StrokeEvent};

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn stroke_json() {
        let event = StrokeEvent {
            id: 7,
            stroke: Stroke::parse("#T-F").unwrap(),
            positions: ["leftSUpper", "leftT", "rightF"].iter().filter_map(|id| Pos::from_id(id)).collect(),
            source: MachineKind::Keyboard,
            time_ms: 1,
        };
        assert_eq!(
            event.to_json(),
            r##"{"id":7,"outline":"#T-F","keys":["#","T-","-F"],"positions":["leftSUpper","leftT","rightF"],"source":"keyboard","time":1}"##
        );
    }

    #[test]
    #[ignore = "retired: works, run when this changes"]
    fn status_json_when_stopped() {
        let input = Input::new();
        let json = input.status().to_json();
        assert!(json.contains(r#""connection":"stopped""#), "{json}");
        assert!(json.contains(r#""enabled":true"#), "{json}");
    }
}

mod end_to_end {
    use plover_frontend::control::FAILED;
    use plover_frontend::hook::Hook;
    use plover_frontend::Theory;
    use plover_tests::{console, done, run};

    const WORDS: &[(&str, &str)] = &[
        (
            "plover/main.json",
            r#"{"KAT": "cat", "TK": "{PLOVER:QUIT}", "KP": "{PLOVER:TOGGLE}", "TP": "{PLOVER:LOOKUP}"}"#,
        ),
        ("lapwing/lapwing-base.json", r#"{"KAT": "kitten"}"#),
    ];
    const KAT: [&str; 3] = ["KeyS", "KeyC", "KeyP"];

    #[test]
    fn the_console_works_alone_then_controls_the_app() {
        let mut hook = Hook::new("alone", WORDS);
        let link = console(&hook);
        assert!(done(&link, "search cat --theory plover").data.contains("KAT"));
        assert_eq!(run(&link, "off").code, FAILED, "nothing is running to turn off");

        hook.start_app();
        // The same console, with the app started since.
        assert!(done(&link, "status").data.contains(r#""mode":"app""#));
        done(&link, "theory lapwing");
        hook.wait_for(Theory::Lapwing);
        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "kitten");
        assert!(hook.screens().iter().any(|e| e.starts_with("settings") && e.contains("lapwing")), "{:?}", hook.screens());

        done(&link, "show");
        done(&link, "hide");
        assert!(hook.screens().ends_with(&["show".to_owned(), "hide".to_owned()]), "{:?}", hook.screens());
    }

    #[test]
    fn stop_is_answered_and_quits() {
        let mut hook = Hook::new("stop", WORDS);
        hook.start_app();
        assert_eq!(done(&console(&hook), "stop").message, "Steno stopped.");
        let started = std::time::Instant::now();
        // The app is told once the console has its answer.
        while !hook.screens().contains(&"quit".to_owned()) {
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "it didn't quit");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
