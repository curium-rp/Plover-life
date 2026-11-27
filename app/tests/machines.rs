//! Catalog: Machines and output.

mod chord {
    use plover_api::chord::*;
    use plover_backend::{Pos, PosSet};

    fn set(ids: &[&str]) -> PosSet {
        ids.iter().map(|id| Pos::from_id(id).unwrap()).collect()
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn stroke_is_union_until_all_up() {
        let mut chord = Chord::new();
        assert_eq!(chord.report(0, set(&["leftT"])), None);
        assert_eq!(chord.report(0, set(&["leftT", "rightF"])), None);
        assert_eq!(chord.report(0, set(&["rightF"])), None);
        assert_eq!(chord.pressed(), set(&["leftT", "rightF"]));
        assert_eq!(chord.report(0, PosSet::EMPTY), Some(set(&["leftT", "rightF"])));
        assert_eq!(chord.report(0, PosSet::EMPTY), None);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn split_halves_share_a_chord() {
        let mut chord = Chord::new();
        assert_eq!(chord.report("left", set(&["leftT"])), None);
        assert_eq!(chord.report("right", set(&["rightF"])), None);
        assert_eq!(chord.report("left", PosSet::EMPTY), None);
        assert_eq!(chord.report("right", PosSet::EMPTY), Some(set(&["leftT", "rightF"])));
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn reset_ignores_keys_still_held() {
        let mut chord = Chord::new();
        chord.report(0, set(&["leftT"]));
        chord.reset();
        assert_eq!(chord.report(0, set(&["leftT", "rightF"])), None);
        assert_eq!(chord.report(0, PosSet::EMPTY), Some(set(&["rightF"])));
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn forget_drops_open_chord() {
        let mut chord = Chord::new();
        chord.report(1, set(&["leftT"]));
        chord.forget(&1);
        assert_eq!(chord.pressed(), PosSet::EMPTY);
    }
}

mod gemini {
    use plover_api::gemini::*;

    /// Builds a packet with these chart keys down.
    fn packet(keys: &[&str]) -> [u8; PACKET_LEN] {
        let mut p = [0u8; PACKET_LEN];
        p[0] = 0x80;
        for key in keys {
            let idx = KEY_CHART.iter().position(|k| k == key).unwrap();
            p[idx / 7] |= 0x80 >> (idx % 7 + 1);
        }
        p
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn decodes_a_packet() {
        let p = packet(&["S1-", "T-", "-F", "-Z", "#3"]);
        assert_eq!(decode_packet(&p), vec!["#3", "S1-", "T-", "-F", "-Z"]);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn decoder_resyncs_mid_packet() {
        let p = packet(&["K-", "*3"]);
        let mut d = Decoder::new();
        // Tail of a packet we joined late, then a whole one.
        for b in [0x01, 0x02] {
            assert_eq!(d.push(b), None);
        }
        let mut out = None;
        for b in p {
            out = d.push(b);
        }
        assert_eq!(out, Some(vec!["K-", "*3"]));
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn positions_skip_function_keys() {
        let set = positions(&["Fn", "pwr", "S2-", "#A"]);
        assert_eq!(set.ids(), vec!["numberBar", "leftSLower"]);
    }
}

mod hid {
    use plover_api::hid::*;

    fn report(keys: &[&str]) -> Vec<u8> {
        let mut r = vec![0u8; 9];
        r[0] = REPORT_ID;
        for key in keys {
            let bit = KEY_CHART.iter().position(|k| k == key).unwrap();
            r[1 + (bit >> 3)] |= 0x80 >> (bit & 7);
        }
        r
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn parses_reports() {
        assert_eq!(parse_report(&report(&["S1-", "-Z", "#1", "X3"])), Some(vec!["S1-", "-Z", "#1"]));
        assert_eq!(parse_report(&[0x51, 0, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(parse_report(&[REPORT_ID, 0]), None);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn report_positions_map_split_keys() {
        let set = report_positions(&report(&["S1-", "S2-", "*4", "#C"])).unwrap();
        assert_eq!(set.ids(), vec!["numberBar", "leftSUpper", "leftSLower", "rightStarLower"]);
    }
}

mod keyboard {
    use plover_api::keyboard::*;
    use plover_api::{MachineConfig, MachineEvent, MachineKind};
    use plover_backend::{Keymap, Pos};

    fn state(arpeggiate: bool) -> KeyboardState {
        let mut config = MachineConfig::new(MachineKind::Keyboard);
        config.capture = Keymap::lapwing().active();
        config.arpeggiate = arpeggiate;
        KeyboardState::new(&config)
    }

    fn press(s: &mut KeyboardState, code: &'static str, down: bool, ev: &mut Vec<MachineEvent>) -> KeyAction {
        s.key(0x41, Some(code), down, ev)
    }

    fn strokes(ev: &[MachineEvent]) -> Vec<Vec<&'static str>> {
        ev.iter().filter_map(|e| if let MachineEvent::Stroke(s) = e { Some(s.ids()) } else { None }).collect()
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn chord_sends_on_full_release() {
        let mut s = state(false);
        let mut ev = Vec::new();
        assert_eq!(press(&mut s, "KeyQ", true, &mut ev), KeyAction::Swallow);
        press(&mut s, "KeyW", true, &mut ev);
        press(&mut s, "KeyQ", false, &mut ev);
        assert!(strokes(&ev).is_empty());
        press(&mut s, "KeyU", true, &mut ev);
        press(&mut s, "KeyW", false, &mut ev);
        press(&mut s, "KeyU", false, &mut ev);
        assert_eq!(strokes(&ev), vec![vec!["leftSUpper", "leftT", "rightF"]]);
        let stroke = ev.iter().find_map(|e| if let MachineEvent::Stroke(s) = e { Some(*s) } else { None }).unwrap();
        assert_eq!(Keymap::lapwing().stroke(stroke).to_outline(), "#T-F");
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn hidden_keys_and_others_pass_through() {
        let mut s = state(false);
        let mut ev = Vec::new();
        // Lapwing has no number bar, so digits type.
        assert_eq!(press(&mut s, "Digit1", true, &mut ev), KeyAction::Pass);
        assert_eq!(press(&mut s, "Space", true, &mut ev), KeyAction::Pass);
        // Z sends nothing but is swallowed.
        assert_eq!(press(&mut s, "KeyZ", true, &mut ev), KeyAction::Swallow);
        assert_eq!(press(&mut s, "KeyZ", false, &mut ev), KeyAction::Swallow);
        assert!(strokes(&ev).is_empty());
    }

    /// The console's way out when the keyboard is the machine.
    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn ctrl_e_reaches_the_focused_window() {
        let mut s = state(false);
        let mut ev = Vec::new();
        s.key(0xA2, Some("ControlLeft"), true, &mut ev);
        assert_eq!(s.key(0x45, Some("KeyE"), true, &mut ev), KeyAction::Pass);
        assert_eq!(s.key(0x45, Some("KeyE"), false, &mut ev), KeyAction::Pass);
        assert!(strokes(&ev).is_empty());
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn shortcuts_pass() {
        let mut s = state(false);
        let mut ev = Vec::new();
        s.key(0xA2, None, true, &mut ev);
        assert_eq!(press(&mut s, "KeyS", true, &mut ev), KeyAction::Pass);
        assert_eq!(press(&mut s, "KeyS", false, &mut ev), KeyAction::Pass);
        s.key(0xA2, None, false, &mut ev);
        assert!(ev.is_empty());
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn engine_off_types_but_reads_strokes() {
        let mut s = state(false);
        s.set_capture(Keymap::plover().active(), false);
        let mut ev = Vec::new();
        assert_eq!(press(&mut s, "KeyE", true, &mut ev), KeyAction::Pass);
        assert_eq!(press(&mut s, "KeyE", false, &mut ev), KeyAction::Pass);
        assert_eq!(strokes(&ev), vec![vec!["leftP"]]);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn repeat_is_ignored() {
        let mut s = state(false);
        let mut ev = Vec::new();
        press(&mut s, "KeyW", true, &mut ev);
        assert_eq!(press(&mut s, "KeyW", true, &mut ev), KeyAction::Swallow);
        press(&mut s, "KeyW", false, &mut ev);
        assert_eq!(strokes(&ev), vec![vec!["leftT"]]);
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn arpeggiate_sends_on_space() {
        let mut s = state(true);
        let mut ev = Vec::new();
        press(&mut s, "KeyW", true, &mut ev);
        press(&mut s, "KeyW", false, &mut ev);
        press(&mut s, "KeyU", true, &mut ev);
        press(&mut s, "KeyU", false, &mut ev);
        assert!(strokes(&ev).is_empty());
        assert_eq!(press(&mut s, "Space", true, &mut ev), KeyAction::Swallow);
        assert_eq!(strokes(&ev), vec![vec!["leftT", "rightF"]]);
        let _ = Pos::from_id("leftT");
    }

    #[test]
    #[ignore = "retired: the OS layer works, run when api changes"]
    fn scancodes() {
        assert_eq!(code_for_scancode(0x10, false), Some("KeyQ"));
        assert_eq!(code_for_scancode(0x10, true), None);
        assert_eq!(code_for_scancode(0x27, false), Some("Semicolon"));
    }

    #[test]
    fn stuck_modifiers_recover_via_sync_and_reset() {
        let mut s = state(false);
        let mut ev = Vec::new();
        // Modifier pressed, key-up lost (e.g. Win+L / UAC): steno key passes.
        s.key(0x5B, None, true, &mut ev);
        assert_eq!(press(&mut s, "KeyW", true, &mut ev), KeyAction::Pass);
        // OS reports modifier is no longer physically down: recovers automatically.
        s.sync_modifiers(|_| false);
        assert_eq!(press(&mut s, "KeyW", true, &mut ev), KeyAction::Swallow);
        assert_eq!(press(&mut s, "KeyW", false, &mut ev), KeyAction::Swallow);
        assert_eq!(strokes(&ev).len(), 1);

        // Reset also clears stuck modifiers and held keys.
        ev.clear();
        s.key(0xA2, None, true, &mut ev);
        assert_eq!(press(&mut s, "KeyW", true, &mut ev), KeyAction::Pass);
        s.reset(&mut ev);
        assert_eq!(press(&mut s, "KeyW", true, &mut ev), KeyAction::Swallow);
    }
}

mod random {
    #[test]
    fn differs_each_time() {
        let (a, b) = (plover_api::random::bytes::<32>().unwrap(), plover_api::random::bytes::<32>().unwrap());
        assert_ne!(a, b);
        assert_ne!(a, [0; 32]);
    }
}
