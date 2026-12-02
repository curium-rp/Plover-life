//! Catalog: Dictionary edits and history.

mod overlay {
    use plover_backend::overlay::*;
    use rusqlite::Connection;

    fn base(key: &str) -> Option<String> {
        match key {
            "KAT" => Some("cat".into()),
            "TKOG" => Some("dog".into()),
            _ => None,
        }
    }

    #[test]
    fn several_dictionaries_are_written_together_or_not_at_all() {
        let o = Overlay::in_memory();
        let cat = [NewCommit::new("KAT", Op::Set, Some("kitten"), Some("cat"))];
        let (main, user) = ("plover/main.json", "plover/user.json");
        let at = (o.revision(main), o.revision(user));
        // The second one moved since: the first is not written either.
        o.append(user, &cat).unwrap();
        assert!(o.append_many(&[(main, Some(at.0), &cat), (user, Some(at.1), &cat)]).is_err());
        assert_eq!(o.revision(main), at.0, "nothing of main.json written");
        let ids = o.append_many(&[(main, Some(at.0), &cat), (user, Some(o.revision(user)), &cat)]).unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(o.revision(main), ids[0][0]);
    }

    fn set(o: &Overlay, key: &str, text: &str) -> i64 {
        o.append("plover/main.json", &[NewCommit::new(key, Op::Set, Some(text), base(key).as_deref())]).unwrap()[0]
    }

    fn now(o: &Overlay) -> Vec<(String, Option<String>)> {
        changes(&o.all("plover/main.json")).into_iter().map(|c| (c.key, c.value)).collect()
    }

    fn undo_once(o: &Overlay) {
        let commits = undo(&o.all("plover/main.json"), base);
        assert!(!commits.is_empty(), "something to undo");
        o.append("plover/main.json", &commits).unwrap();
    }

    #[test]
    fn set_delete_and_reset() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        set(&o, "HAOEU", "hi");
        o.append("plover/main.json", &[NewCommit::new("TKOG", Op::Delete, None, Some("dog"))]).unwrap();
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into())), ("HAOEU".into(), Some("hi".into())), ("TKOG".into(), None)]);
        o.append("plover/main.json", &[NewCommit::new("KAT", Op::Reset, None, Some("cat"))]).unwrap();
        assert_eq!(now(&o).len(), 2);
        assert!(o.all("plover/other.json").is_empty(), "each dictionary has its own history");
    }

    #[test]
    fn undo_steps_back_one_commit_at_a_time() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        set(&o, "KAT", "kitty");
        undo_once(&o);
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
        undo_once(&o);
        assert!(now(&o).is_empty(), "back to the base");
        assert!(undo(&o.all("plover/main.json"), base).is_empty());
        assert_eq!(o.all("plover/main.json").len(), 4, "undo is in the history too");
    }

    #[test]
    fn restore_and_undoing_it() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        o.append("plover/main.json", &[NewCommit::new("*", Op::ResetDict, None, None)]).unwrap();
        assert!(now(&o).is_empty());
        set(&o, "HAOEU", "hi");
        undo_once(&o); // the hi
        undo_once(&o); // the restore
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
    }

    #[test]
    fn undoing_a_restore_after_an_undone_edit_of_the_same_key() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        o.append("plover/main.json", &[NewCommit::new("*", Op::ResetDict, None, None)]).unwrap();
        set(&o, "KAT", "kitty");
        undo_once(&o); // the kitty: a reset of KAT, which must not outlive it
        undo_once(&o); // the restore
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
    }

    #[test]
    fn one_edit_of_two_commits_is_undone_at_once() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        // The stroke changed: KAT deleted, KATS added, in one edit.
        let ids = o
            .append("plover/main.json", &[NewCommit::new("KAT", Op::Delete, None, Some("cat")), NewCommit::new("KATS", Op::Set, Some("kitten"), None)])
            .unwrap();
        assert!(o.all("plover/main.json").iter().filter(|c| ids.contains(&c.id)).all(|c| c.batch == ids[0]));
        undo_once(&o);
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
    }

    #[test]
    fn any_edit_can_be_reverted_unless_edited_again() {
        let o = Overlay::in_memory();
        let kat = set(&o, "KAT", "kitten");
        let hi = set(&o, "HAOEU", "hi");
        let dog = o.append("plover/main.json", &[NewCommit::new("TKOG", Op::Delete, None, Some("dog"))]).unwrap()[0];
        let all = o.all("plover/main.json");
        // The middle one, with newer edits of other entries after it.
        o.append("plover/main.json", &revert(&all, &[hi], base, "revert").unwrap()).unwrap();
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into())), ("TKOG".into(), None)]);
        // KAT edited again: its first edit is refused.
        let kitty = set(&o, "KAT", "kitty");
        assert!(matches!(revert(&o.all("plover/main.json"), &[kat], base, "revert"), Err(Blocked::Later { id, .. }) if id == kitty));
        // Both KAT edits at once (a group): back to the file.
        o.append("plover/main.json", &revert(&o.all("plover/main.json"), &[kat, kitty], base, "revert").unwrap()).unwrap();
        assert_eq!(now(&o), [("TKOG".into(), None)]);
        assert_eq!(revert(&o.all("plover/main.json"), &[hi], base, "revert"), Err(Blocked::Nothing), "reverted already");
        // Reverting that revert does the two KAT edits again.
        let undo_batch = o.all("plover/main.json").last().unwrap().batch;
        o.append("plover/main.json", &revert(&o.all("plover/main.json"), &[undo_batch], base, "revert").unwrap()).unwrap();
        assert_eq!(now(&o), [("TKOG".into(), None), ("KAT".into(), Some("kitty".into()))]);
        assert!(revert(&o.all("plover/main.json"), &[undo_batch], base, "revert").is_err(), "done again already");
        // A restore after an edit blocks reverting it.
        o.append("plover/main.json", &[NewCommit::new("*", Op::ResetDict, None, None)]).unwrap();
        assert!(matches!(revert(&o.all("plover/main.json"), &[dog], base, "revert"), Err(Blocked::Restored { .. })));
    }

    #[test]
    fn steps_show_each_entry_before_and_after() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        set(&o, "KAT", "kitty");
        o.append("plover/main.json", &[NewCommit::new("TKOG", Op::Delete, None, Some("dog"))]).unwrap();
        undo_once(&o); // TKOG back
        let all = o.all("plover/main.json");
        let s: Vec<_> = steps(&all).into_iter().map(|s| (s.before, s.after, s.live)).collect();
        let t = |x: &str| Some(x.to_owned());
        assert_eq!(s, [(t("cat"), t("kitten"), true), (t("kitten"), t("kitty"), true), (t("dog"), None, false), (None, t("dog"), false)]);
        let mut timed = all.clone();
        timed[2].created_at = timed[1].created_at + 11 * 60_000;
        timed[3].created_at = timed[2].created_at + 1;
        assert_eq!(sessions(&timed, 10 * 60_000), [0, 0, 1, 1]);
    }

    #[test]
    fn an_older_table_gets_its_batch_column() {
        let dir = std::env::temp_dir().join(format!("overlay-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("dict_edits.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE dict_commits (id INTEGER PRIMARY KEY AUTOINCREMENT, dict_id TEXT NOT NULL, outline TEXT NOT NULL, op TEXT NOT NULL,
                 translation TEXT, base_before TEXT, created_at INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '', undoes INTEGER);
                 INSERT INTO dict_commits (dict_id, outline, op, translation, created_at) VALUES ('plover/main.json', 'KAT', 'set', 'kitten', 1);",
            )
            .unwrap();
        assert_eq!(Overlay::open_read_only(&path).all("plover/main.json")[0].batch, 1, "read-only: its id");
        let o = Overlay::open(&path);
        assert_eq!(o.all("plover/main.json")[0].batch, 1);
        set(&o, "HAOEU", "hi");
        undo_once(&o);
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
        drop(o);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_changed_base_is_an_update_unless_it_agrees() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        set(&o, "TKOG", "puppy");
        let all = changes(&o.all("plover/main.json"));
        let updated = |key: &str| match key {
            "KAT" => Some("cats".into()),
            "TKOG" => Some("puppy".into()),
            _ => None,
        };
        let found = updates(&all, updated);
        assert_eq!(found, [Update { key: "KAT".into(), base_before: Some("cat".into()), base_now: Some("cats".into()), mine: Some("kitten".into()) }]);
        assert_eq!(redundant(&all, updated), ["TKOG"]);
        assert!(updates(&all, base).is_empty(), "nothing changed upstream");
    }

    #[test]
    fn commits_survive_reopening() {
        let dir = std::env::temp_dir().join(format!("ploverrs-overlay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("dict_edits.db");
        set(&Overlay::open(&path), "KAT", "kitten");
        let again = Overlay::open(&path);
        assert_eq!(now(&again), [("KAT".into(), Some("kitten".into()))]);
        assert!(Overlay::open_read_only(&path).append("plover/main.json", &[]).is_err());
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

mod overlay_stock {
    use plover_backend::overlay::{Overlay, StockFile, StockUpdate};

    #[test]
    fn stock_rows_read_back() {
        let o = Overlay::in_memory();
        let f = StockFile { dict_id: "lapwing/a.json".into(), version: "1.0".into(), hash: "h".into(), state: "current".into() };
        o.set_stock_file(&f).unwrap();
        o.set_stock_file(&StockFile { state: "pending".into(), ..f.clone() }).unwrap();
        assert_eq!(o.stock_files(), [StockFile { state: "pending".into(), ..f }]);
        let u = StockUpdate {
            id: 0,
            dict_id: "lapwing/a.json".into(),
            from_ver: Some("1.0".into()),
            to_ver: "1.1".into(),
            decision: "offered".into(),
            added: 1,
            changed: 2,
            removed: 3,
            hand_edited: true,
            at: 0,
        };
        let id = o.add_stock_update(&u).unwrap();
        o.set_stock_decision(id, "accepted").unwrap();
        let read = &o.stock_updates()[0];
        assert_eq!((read.decision.as_str(), read.changed, read.hand_edited), ("accepted", 2, true));
        o.put_snapshot("lapwing/a.json", "1.0", b"old").unwrap();
        o.put_snapshot("lapwing/a.json", "1.1", b"newer").unwrap();
        assert_eq!(o.snapshot("lapwing/a.json"), Some(("1.1".into(), b"newer".to_vec())));
        assert!(Overlay::unavailable(String::new()).set_stock_file(&o.stock_files()[0]).is_err());
    }
}

mod overlay_tidy {
    use plover_backend::overlay::*;

    const D: &str = "plover/main.json";

    fn base(key: &str) -> Option<String> {
        match key {
            "KAT" => Some("cat".into()),
            "TKOG" => Some("dog".into()),
            _ => None,
        }
    }

    fn set(o: &Overlay, key: &str, text: &str) -> i64 {
        o.append(D, &[NewCommit::new(key, Op::Set, Some(text), base(key).as_deref())]).unwrap()[0]
    }

    fn now(o: &Overlay) -> Vec<(String, Option<String>)> {
        let mut v: Vec<_> = changes(&o.all(D)).into_iter().map(|c| (c.key, c.value)).collect();
        v.sort();
        v
    }

    fn tidy(o: &Overlay, delete: &[i64], insert: &[(i64, i64, NewCommit)]) -> usize {
        o.rewrite(D, o.revision(D), delete, insert, &base).unwrap()
    }

    #[test]
    fn steps_mark_lines_a_restore_drops_and_what_can_be_redone() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        set(&o, "HAOEU", "hi");
        o.append(D, &[o.all(D).iter().find(|c| c.key == "HAOEU").map(|_| NewCommit::new("HAOEU", Op::Reset, None, None)).unwrap()]).unwrap();
        o.append(D, &undo(&o.all(D), base)).unwrap(); // the reset: an undo line, redoable
        o.append(D, &[NewCommit::new("*", Op::ResetDict, None, None)]).unwrap();
        let s = steps(&o.all(D));
        let state: Vec<_> = s.iter().map(|s| (s.live, s.dropped, s.redoable)).collect();
        assert_eq!(state, [(false, true, false), (false, true, false), (false, false, false), (false, false, false), (true, false, false)]);
        // Before the restore the undo line could be redone; after, not.
        let mut earlier = o.all(D);
        earlier.pop();
        assert!(steps(&earlier)[3].redoable);
        assert!(revert(&earlier, &[earlier[3].batch], base, "revert").is_ok());
    }

    #[test]
    fn cleanup_keeps_every_entry_as_it_is() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        set(&o, "TKOG", "puppy");
        set(&o, "TKOG", "dog"); // back to the file's own
        set(&o, "HAOEU", "hi");
        o.append(D, &undo(&o.all(D), base)).unwrap(); // the hi, and its undo
        set(&o, "SKWR", "j");
        o.append(D, &[NewCommit::new("SKWR", Op::Reset, None, None)]).unwrap();
        let before = now(&o);
        let gone = cleanup(&o.all(D), base);
        assert_eq!(tidy(&o, &gone, &[]), 6);
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
        assert!(before.contains(&("KAT".into(), Some("kitten".into()))));
        assert_eq!(o.all(D).len(), 1, "only the kitten is left");
        // A restore in force becomes permanent.
        set(&o, "HAOEU", "hey");
        o.append(D, &[NewCommit::new("*", Op::ResetDict, None, None)]).unwrap();
        set(&o, "TKOG", "puppy");
        tidy(&o, &cleanup(&o.all(D), base), &[]);
        assert_eq!(now(&o), [("TKOG".into(), Some("puppy".into()))]);
        assert_eq!(o.all(D).len(), 1);
        assert!(cleanup(&o.all(D), base).is_empty(), "nothing more to clean");
    }

    #[test]
    fn a_rewrite_that_changes_an_answer_is_rolled_back() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        let kitty = set(&o, "KAT", "kitty");
        assert!(o.rewrite(D, o.revision(D), &[kitty], &[], &base).is_err());
        assert_eq!(o.all(D).len(), 2);
        assert!(o.rewrite(D, o.revision(D) - 1, &[], &[], &base).is_err(), "edited since");
    }

    #[test]
    fn squash_folds_the_older_lines_into_one_per_entry() {
        let o = Overlay::in_memory();
        let first = set(&o, "KAT", "kitten");
        set(&o, "KAT", "kitty");
        set(&o, "TKOG", "puppy");
        let delete = o.append(D, &[NewCommit::new("HAOEU", Op::Delete, None, None)]).unwrap()[0];
        let later = set(&o, "KAT", "cats");
        let before = now(&o);
        let s = squash(&o.all(D), delete).unwrap();
        assert_eq!(s.delete.len(), 4);
        assert_eq!(s.insert.iter().map(|(id, ..)| *id).collect::<Vec<_>>(), [first, first + 1, first + 2], "the smallest ids");
        tidy(&o, &s.delete, &s.insert);
        assert_eq!(now(&o), before);
        let all = o.all(D);
        assert_eq!(all.len(), 4);
        assert!(all[..3].iter().all(|c| c.note == "squash" && c.batch == c.id));
        // The line after still reverts to the squashed value.
        o.append(D, &revert(&all, &[later], base, "revert").unwrap()).unwrap();
        assert!(now(&o).contains(&("KAT".into(), Some("kitty".into()))));
        // Not past a line a later one undid: the nearest safe one instead.
        let all = o.all(D);
        assert_eq!(squash(&all, later), Err(Unsafe { nearest: Some(all[2].id) }));
    }

    #[test]
    fn squash_takes_in_the_rest_of_an_edit() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        // A changed stroke: two lines, one edit.
        let moved = o.append(D, &[NewCommit::new("KAT", Op::Delete, None, Some("cat")), NewCommit::new("KA*T", Op::Set, Some("kitten"), None)]).unwrap();
        set(&o, "TKOG", "puppy");
        let s = squash(&o.all(D), moved[0]).unwrap();
        assert_eq!(s.delete.len(), 3, "the whole edit, not half of it");
        tidy(&o, &s.delete, &s.insert);
        let all = o.all(D);
        assert!(all.iter().all(|c| all.iter().filter(|o| o.batch == c.batch).count() == 1), "no batch spans the squashed lines and the rest");
    }

    #[test]
    fn going_back_reverts_everything_after_the_line() {
        let o = Overlay::in_memory();
        let here = set(&o, "KAT", "kitten");
        set(&o, "KAT", "kitty");
        set(&o, "TKOG", "puppy");
        o.append(D, &[NewCommit::new("*", Op::ResetDict, None, None)]).unwrap();
        set(&o, "HAOEU", "hi");
        let all = o.all(D);
        let batches = goto_batches(&all, here).unwrap();
        o.append(D, &revert(&all, &batches, base, "revert").unwrap()).unwrap();
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
        assert_eq!(goto_batches(&o.all(D), o.revision(D)), Some(Vec::new()), "nothing after the newest");
    }

    #[test]
    fn backups_forget_and_histories() {
        let dir = std::env::temp_dir().join(format!("overlay-tidy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let o = Overlay::open(&dir.join("dict_edits.db"));
        set(&o, "KAT", "kitten");
        o.append("plover/old.json", &[NewCommit::new("TKOG", Op::Set, Some("puppy"), None)]).unwrap();
        assert_eq!(o.histories(), [("plover/main.json".into(), 1), ("plover/old.json".into(), 1)]);
        let made = o.backup().unwrap().unwrap();
        assert!(made.starts_with(dir.join("backups")));
        assert_eq!(o.forget("plover/old.json").unwrap(), 1);
        set(&o, "KAT", "kitty");
        let file = o.backups()[0].file.clone();
        assert_eq!(o.restore_backup(&file).unwrap(), 2);
        assert_eq!(o.histories().len(), 2, "the forgotten one is back");
        assert_eq!(now(&o), [("KAT".into(), Some("kitten".into()))]);
        assert_eq!(o.backups().len(), 2, "the one before the restore was kept too");
        for _ in 0..4 {
            o.backup().unwrap();
        }
        assert_eq!(o.backups().len(), KEEP_BACKUPS);
        drop(o);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rename_onto_a_removed_dictionarys_history_is_refused() {
        let o = Overlay::in_memory();
        set(&o, "KAT", "kitten");
        o.append("plover/old.json", &[NewCommit::new("TKOG", Op::Set, Some("puppy"), None)]).unwrap();
        assert!(o.rename_dict(D, "plover/old.json").is_err());
        o.forget("plover/old.json").unwrap();
        o.rename_dict(D, "plover/old.json").unwrap();
        assert_eq!(o.all("plover/old.json").len(), 1);
    }
}

mod dictionary_edit {
    use plover_backend::dictionary::{DictionaryFile, Edit, EditError, Notation};

    const N: Notation = Notation::PLOVER;

    fn file(text: &str) -> DictionaryFile {
        DictionaryFile::parse(text).unwrap()
    }

    #[test]
    fn changes_only_the_edited_line() {
        let mut d = file("{\n\"KAT\": \"cat\",\n\"QQ\": \"bad key\",\n\"N\": 5,\n\"TKOG\": \"dog\"\n}\n");
        d.apply(Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound\n\"é\"" }, N).unwrap();
        assert_eq!(d.to_text(), "{\n\"KAT\": \"cat\",\n\"QQ\": \"bad key\",\n\"N\": 5,\n\"TKOG\": \"hound\\n\\\"é\\\"\"\n}\n");
    }

    #[test]
    fn keeps_indent_and_line_endings() {
        let text = "{\r\n  \"KAT\": \"cat\"\r\n}\r\n";
        assert_eq!(file(text).to_text(), text);
        assert_eq!(file("{\n}\n").to_text(), "{\n}\n");
    }

    #[test]
    fn duplicates_act_as_one_entry() {
        let mut d = file(r##"{"1": "first", "#S": "second"}"##);
        assert_eq!(d.entries(N).len(), 1);
        assert_eq!(d.apply(Edit::Delete { key: "#S", expected: "first" }, N), Err(EditError::Stale));
        d.apply(Edit::Delete { key: "#S", expected: "second" }, N).unwrap();
        assert!(d.entries(N).is_empty(), "the hidden duplicate must not come back");
    }

    #[test]
    fn never_overwrites_silently() {
        let mut d = file(r#"{"KAT": "cat", "TKOG": "dog"}"#);
        assert!(matches!(d.apply(Edit::Add { stroke: "kat", translation: "x" }, N), Err(EditError::Taken { .. })));
        assert!(matches!(d.apply(Edit::Change { key: "KAT", expected: "cat", stroke: "TKOG", translation: "cat" }, N), Err(EditError::Taken { .. })));
        assert_eq!(d.apply(Edit::Change { key: "KAT", expected: "old", stroke: "KAT", translation: "x" }, N), Err(EditError::Stale));
        assert_eq!(d.entries(N)[0].translation, "cat");
    }

    #[test]
    fn checks_strokes() {
        let mut d = DictionaryFile::default();
        for bad in ["", "/", "KAT/", "KAT//TKOG", "QQ", "TAK"] {
            assert!(matches!(d.apply(Edit::Add { stroke: bad, translation: "x" }, N), Err(EditError::NotSteno(_))), "{bad}");
        }
        assert!(d.apply(Edit::Add { stroke: "1", translation: "x" }, Notation::LAPWING).is_err());
        assert_eq!(d.apply(Edit::Add { stroke: " hrap weupbg ", translation: "x" }, N), Ok(Some("HRAP/WEUPBG".into())));
        assert_eq!(d.apply(Edit::Add { stroke: "/TEFT", translation: "test" }, N), Ok(Some("/TEFT".into())));
    }

    #[test]
    fn a_bad_key_can_be_fixed() {
        let mut d = file(r#"{"QQ": "x"}"#);
        assert_eq!(d.apply(Edit::Change { key: "QQ", expected: "x", stroke: "KAT", translation: "x" }, N), Ok(Some("KAT".into())));
    }

    #[test]
    fn a_deleted_key_comes_back_as_it_was_written() {
        let mut d = file(r#"{"qqq!": "lower", "KAT": "cat"}"#);
        d.apply(Edit::Delete { key: "qqq!", expected: "lower" }, N).unwrap();
        assert_eq!(d.entries(N)[0].translation, "cat");
        assert_eq!(d.apply(Edit::Restore { key: "qqq!", translation: "lower" }, N), Ok(Some("qqq!".into())));
        assert!(matches!(d.apply(Edit::Restore { key: "qqq!", translation: "again" }, N), Err(EditError::Taken { .. })));
        assert!(matches!(d.apply(Edit::Restore { key: "KAT", translation: "again" }, N), Err(EditError::Taken { .. })));
    }
}

mod dictionary_role {
    use plover_backend::dictionary::Role;

    #[test]
    fn roles_by_file() {
        assert_eq!(Role::of("user.json"), Role::Words);
        assert_eq!(Role::of("lapwing-commands.json"), Role::Commands);
        assert_eq!(Role::of("emily-symbols.py"), Role::Module);
    }
}

mod databases {
    use plover_backend::databases::{split_old, Files, EDITS, OLD, SETTINGS};
    use rusqlite::Connection;

    fn count(db: &Connection, table: &str) -> Option<i64> {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).ok()
    }

    #[test]
    fn plover_db_splits_once_and_is_kept_as_old() {
        let dir = std::env::temp_dir().join(format!("ploverrs-split-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        {
            let db = Connection::open(dir.join(OLD)).unwrap();
            db.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA user_version = 2;
                 CREATE TABLE settings (zone TEXT, key TEXT, value TEXT);
                 INSERT INTO settings VALUES ('app.theme', 'theme', '\"light\"');
                 CREATE TABLE dict_commits (id INTEGER PRIMARY KEY, dict_id TEXT);
                 INSERT INTO dict_commits (dict_id) VALUES ('plover/main.json'), ('plover/user.json');",
            )
            .unwrap();
        }
        let files = Files::in_folder(&dir);
        assert_eq!((files.settings.file_name().unwrap(), files.edits.file_name().unwrap()), (OLD.as_ref(), OLD.as_ref()));
        assert!(split_old(&dir).unwrap());
        assert!(!dir.join(OLD).exists() && dir.join("plover.db.old").exists());
        let settings = Connection::open(dir.join(SETTINGS)).unwrap();
        assert_eq!(count(&settings, "settings"), Some(1));
        assert_eq!(count(&settings, "dict_commits"), None);
        assert_eq!(settings.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        let edits = Connection::open(dir.join(EDITS)).unwrap();
        assert_eq!((count(&edits, "dict_commits"), count(&edits, "settings")), (Some(2), None));
        assert!(!split_old(&dir).unwrap(), "only once");
        assert_eq!(Files::in_folder(&dir).settings, dir.join(SETTINGS));
        drop((settings, edits));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_folder_has_nothing_to_split() {
        let dir = std::env::temp_dir().join(format!("ploverrs-split-none-{}", std::process::id()));
        assert!(!split_old(&dir).unwrap());
        assert_eq!(Files::in_folder(&dir).edits, dir.join(EDITS));
    }
}

mod store {
    use plover_backend::json::Value;
    use plover_frontend::{reader, Store, Theory};

    #[test]
    fn imports_once_and_skips_what_does_not_fit() {
        let store = Store::in_memory();
        store.import_ui(r#"{"app.theme": {"theme": "system", "accent": "puce"}, "app.steno_input": {"baud": "115200"}}"#).unwrap();
        let json = store.to_json();
        let saved = reader::parse(&json).unwrap();
        let values = saved.get("values").unwrap();
        let text = |zone: &str, key: &str| values.get(zone).and_then(|z| z.get(key)).and_then(Value::as_str).map(str::to_owned);
        assert_eq!(text("app.theme", "theme").as_deref(), Some("system"));
        assert_eq!(text("app.theme", "accent").as_deref(), Some("blue"));
        assert_eq!(text("app.steno_input", "baud").as_deref(), Some("115200"));

        store.import_ui(r#"{"app.theme": {"theme": "light"}}"#).unwrap();
        assert!(store.to_json().contains(r#""theme":"system""#), "the import ran twice");
    }

    #[test]
    fn import_waits_for_data_and_keeps_newer_changes() {
        let store = Store::in_memory();
        store.import_ui("{}").unwrap();
        assert!(store.to_json().contains(r#""imported_ui":false"#), "finding nothing used up the import");

        store.save(r#"{"app.theme": {"theme": "light"}}"#).unwrap();
        store.import_ui(r#"{"app.theme": {"theme": "system", "accent": "rose"}}"#).unwrap();
        let json = store.to_json();
        assert!(json.contains(r#""theme":"light""#) && json.contains(r#""accent":"rose""#), "{json}");
    }

    #[test]
    fn screens_cannot_name_dictionary_files() {
        let store = Store::in_memory();
        assert!(store.save(r#"{"app.dicts_plover": {"stack": [{"file": "C:\\secrets.json", "enabled": true}]}}"#).is_err());
        assert_eq!(store.stack(Theory::Plover), Theory::Plover.default_stack());
    }
}

mod library {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use plover_api::MachineKind;
    use plover_backend::{Output, StackItem, Stroke};
    use plover_frontend::{json, reader, Edit, Library, LoadState, Store, StrokeEvent, Theory, Translator};

    struct Bench {
        dir: PathBuf,
        store: Arc<Store>,
        library: Library,
        translator: Arc<Translator>,
        typed: Arc<Mutex<Vec<Output>>>,
    }

    impl Bench {
        fn new(name: &str) -> Bench {
            let dir = std::env::temp_dir().join(format!("ploverrs-library-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("plover")).unwrap();
            std::fs::write(dir.join("plover/main.json"), "{\n\"KAT\": \"cat\",\n\"TKOG\": \"dog\"\n}\n").unwrap();
            std::fs::write(dir.join("plover/commands.json"), "{\n\"TP-PL\": \"{.}\"\n}\n").unwrap();
            let typed = Arc::new(Mutex::new(Vec::new()));
            let sink = typed.clone();
            let translator = Arc::new(Translator::with_output(
                Some(dir.clone()),
                Arc::new(move |o: &Output| {
                    sink.lock().unwrap().push(o.clone());
                    Ok(())
                }),
            ));
            let store = Arc::new(Store::in_memory());
            translator.use_store(store.clone());
            translator.set_theory_blocking(Theory::Plover);
            let library = Library::new(store.clone(), translator.clone());
            Bench { dir, store, library, translator, typed }
        }

        fn stroke(&self, outline: &str) -> Vec<Output> {
            self.typed.lock().unwrap().clear();
            self.translator.translate(&StrokeEvent {
                id: 1,
                stroke: Stroke::parse(outline).unwrap(),
                positions: Default::default(),
                source: MachineKind::Keyboard,
                time_ms: 0,
            });
            self.typed.lock().unwrap().clone()
        }

        fn edit(&self, file: &str, edit: Edit<'_>) -> Result<String, String> {
            self.library.edit(Theory::Plover, file, edit)
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn text(s: &str) -> Vec<Output> {
        vec![Output::Text(s.into())]
    }

    #[test]
    fn an_edit_changes_the_next_stroke_and_keeps_the_history() {
        let b = Bench::new("edit");
        assert_eq!(b.stroke("KAT"), text(" cat"));
        b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" hound"));
        b.stroke("*");
        // "cat" was written before the edit and can still be taken back.
        assert_eq!(b.stroke("*"), vec![Output::Backspaces(4)]);
    }

    #[test]
    fn an_older_edit_is_reverted_and_the_revert_taken_back() {
        let b = Bench::new("revert");
        b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap();
        b.edit("main.json", Edit::Change { key: "KAT", expected: "cat", stroke: "KAT", translation: "kitten" }).unwrap();
        let log = b.library.history(Theory::Plover, "main.json", 10).unwrap();
        assert!(log.contains(r#""before":"dog","after":"hound""#), "{log}");
        let first = |log: &str| -> i64 {
            let at = log.rfind(r#""batch":"#).unwrap() + 8;
            log[at..].split(',').next().unwrap().parse().unwrap()
        };
        // The older edit, with a newer one after it.
        let done = b.library.revert(Theory::Plover, "main.json", &[first(&log)]).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" dog"));
        assert_eq!(b.stroke("KAT"), text(" kitten"));
        // Reverting the revert does the edit again.
        let batch: i64 = done.split(r#""batch":"#).nth(1).unwrap().trim_end_matches('}').parse().unwrap();
        b.library.revert(Theory::Plover, "main.json", &[batch]).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" hound"));
        assert!(b.library.revert(Theory::Plover, "main.json", &[batch]).is_err(), "done again already");
        // The theory's timeline has every dictionary's edits, each with its file.
        b.edit("commands.json", Edit::Add { stroke: "TKPWHR", translation: "glee" }).unwrap();
        let every = b.library.history_all(Theory::Plover, 100).unwrap();
        assert!(every.contains(r#""file":"main.json""#) && every.contains(r#""file":"commands.json""#), "{every}");
        assert!(every.starts_with(r#"{"total":5,"rows":[{"file":"commands.json""#), "newest first: {every}");
        assert!(every.contains(r#"{"file":"main.json","total":4}"#), "counts: {every}");
    }

    /// `[(file, batch)]` of a multi-dictionary result's `files`, and its `batch` for a one-file result.
    fn batches(json: &str) -> Vec<(String, i64)> {
        let v = reader::parse(json).unwrap();
        let num = |v: &reader::Value| match v {
            reader::Value::Number(n) => n.parse::<i64>().unwrap(),
            other => panic!("not a number: {other:?}"),
        };
        match v.get("files") {
            Some(reader::Value::Array(files)) => files.iter().map(|f| (f.get("file").and_then(|x| x.as_str()).unwrap().to_owned(), num(f.get("batch").unwrap()))).collect(),
            _ => vec![(String::new(), num(v.get("batch").unwrap()))],
        }
    }

    #[test]
    fn an_edit_s_batch_takes_back_that_edit_not_the_newest() {
        let b = Bench::new("batch");
        let hound = b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap();
        b.edit("main.json", Edit::Change { key: "KAT", expected: "cat", stroke: "KAT", translation: "kitten" }).unwrap();
        // A toast's Undo for the first edit, after a second one.
        b.library.revert(Theory::Plover, "main.json", &[batches(&hound)[0].1]).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" dog"));
        assert_eq!(b.stroke("KAT"), text(" kitten"));
        // One dictionary named twice is one revert.
        let kitten = batches(&b.edit("main.json", Edit::Change { key: "KAT", expected: "kitten", stroke: "KAT", translation: "kit" }).unwrap())[0].1;
        let hound = batches(&b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap())[0].1;
        b.library.revert_many(Theory::Plover, &[("main.json".to_owned(), vec![kitten]), ("main.json".to_owned(), vec![hound])]).unwrap();
        assert_eq!((b.stroke("KAT"), b.stroke("TKOG")), (text(" kitten"), text(" dog")));
        // No change, no batch.
        let same = b.edit("main.json", Edit::Change { key: "KAT", expected: "kitten", stroke: "KAT", translation: "kitten" }).unwrap();
        assert_eq!(batches(&same)[0].1, 0, "{same}");
    }

    #[test]
    fn change_everywhere_is_one_change_in_every_dictionary_and_one_undo() {
        let b = Bench::new("everywhere");
        b.edit("commands.json", Edit::Add { stroke: "KA*T", translation: "cat" }).unwrap();
        let done = b.library.change_everywhere(Theory::Plover, "cat", "kitten").unwrap();
        assert!(done.starts_with(r#"{"changed":2,"#), "{done}");
        assert_eq!(b.stroke("KAT"), text(" kitten"));
        assert_eq!(b.stroke("KA*T"), text(" kitten"));
        let files = batches(&done);
        assert_eq!(files.len(), 2, "one batch per dictionary: {done}");
        // Its Undo: every dictionary back at once.
        let list: Vec<(String, Vec<i64>)> = files.into_iter().map(|(f, batch)| (f, vec![batch])).collect();
        b.library.revert_many(Theory::Plover, &list).unwrap();
        assert_eq!(b.stroke("KAT"), text(" cat"));
        assert_eq!(b.stroke("KA*T"), text(" cat"));
        assert!(b.library.change_everywhere(Theory::Plover, "nothing writes this", "x").is_err());
    }

    #[test]
    fn several_dictionaries_are_checked_before_any_is_written() {
        let b = Bench::new("all-or-none");
        b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap();
        // TP-PL has no edit in commands.json: the whole reset is refused.
        let both = [("main.json".to_owned(), "TKOG".to_owned()), ("commands.json".to_owned(), "TP-PL".to_owned())];
        assert!(b.library.reset_entries(Theory::Plover, &both).is_err());
        assert_eq!(b.stroke("TKOG"), text(" hound"), "nothing written");
        let done = b.library.reset_entries(Theory::Plover, &both[..1]).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" dog"));
        b.library.revert_many(Theory::Plover, &[("main.json".to_owned(), vec![batches(&done)[0].1])]).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" hound"), "the reset taken back");
    }

    /// The top-level keys of the type `core/dictionaries.js` documents for
    /// `command`'s result (its `@returns {Promise<...>}`, or the `@typedef`
    /// it names): `(key, optional)`.
    fn documented(js: &str, command: &str) -> Vec<(String, bool)> {
        let call = js.find(&format!("call(\"{command}\"")).unwrap_or_else(|| panic!("{command} is not called in dictionaries.js"));
        let export = js[..call].rfind("export").unwrap();
        let doc = &js[js[..export].rfind("export").unwrap_or(0)..export];
        let at = doc.rfind("@returns {Promise<").unwrap_or_else(|| panic!("{command}: no @returns {{Promise<...>}}")) + "@returns {Promise<".len();
        let literal = if doc[at..].starts_with('{') {
            balanced(&doc[at..])
        } else {
            let name: String = doc[at..].chars().take_while(|c| c.is_alphanumeric()).collect();
            // `@typedef {{ ... }} Name`: up to the inner `}`, just before `} Name`.
            let end = js.find(&format!("}}}} {name}")).unwrap_or_else(|| panic!("{command}: no @typedef {name}")) + 1;
            let mut depth = 0;
            let start = js[..end].char_indices().rev().find(|&(_, c)| {
                depth += match c { '}' => 1, '{' => -1, _ => 0 };
                depth == 0
            }).unwrap().0;
            &js[start..end]
        };
        // Top level only: split at commas outside any bracket.
        let inner = literal[1..literal.len() - 1].replace("\n *", " ");
        let mut parts = vec![String::new()];
        let mut depth = 0;
        for c in inner.chars() {
            match c {
                '{' | '<' | '(' | '[' => depth += 1,
                '}' | '>' | ')' | ']' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(String::new());
                    continue;
                }
                _ => {}
            }
            parts.last_mut().unwrap().push(c);
        }
        parts.iter().filter_map(|p| p.split_once(':')).map(|(k, _)| (k.trim().trim_end_matches('?').to_owned(), k.trim().ends_with('?'))).collect()
    }

    /// `{ ... }` at the start of `text`, braces balanced.
    fn balanced(text: &str) -> &str {
        let mut depth = 0;
        for (i, c) in text.char_indices() {
            depth += match c { '{' => 1, '}' => -1, _ => 0 };
            if depth == 0 {
                return &text[..=i];
            }
        }
        panic!("unbalanced: {text}")
    }

    /// Item 6 of the tech-debt list: the JSON a dict command answers and the
    /// type the JS screens are told it has, kept in step. Every key sent is
    /// documented; every key documented as always there is sent.
    #[test]
    fn dict_results_match_their_documented_types() {
        let js = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../gui/ui/js/core/dictionaries.js")).unwrap();
        let b = Bench::new("shapes");
        let t = Theory::Plover;
        let hound = b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap();
        let batch = batches(&hound)[0].1;
        let reverted = b.library.revert(t, "main.json", &[batch]).unwrap();
        // Its own batch, reverted, does the edit again.
        let again = b.library.revert_many(t, &[("main.json".to_owned(), vec![batches(&reverted)[0].1])]).unwrap();
        let results = [
            ("dict_list", b.library.list(t).unwrap()),
            ("dict_entries", b.library.entries(t, "main.json", "", 0, 10).unwrap()),
            ("dict_edit", hound.clone()),
            ("dict_history", b.library.history(t, "main.json", 10).unwrap()),
            ("dict_history_all", b.library.history_all(t, 10).unwrap()),
            ("dict_revert", reverted),
            ("dict_revert_many", again),
            ("dict_change_everywhere", b.library.change_everywhere(t, "cat", "kitten").unwrap()),
            ("dict_reset_entry", b.library.reset_entry(t, "main.json", "KAT").unwrap()),
            ("dict_undo", b.library.undo(t, "main.json").unwrap()),
            ("dict_reset_entries", b.library.reset_entries(t, &[("main.json".to_owned(), "KAT".to_owned())]).unwrap()),
            ("dict_revert_group", b.library.revert_group(t, None, 0).unwrap_or_else(|e| panic!("revert_group: {e}"))),
            ("dict_restore", {
                b.edit("main.json", Edit::Add { stroke: "HAOEU", translation: "hi" }).unwrap();
                b.library.restore_dict(t, "main.json").unwrap()
            }),
        ];
        let mut wrong = Vec::new();
        for (command, json) in &results {
            let value = reader::parse(json).unwrap();
            let sent: Vec<&str> = value.as_object().unwrap_or_else(|| panic!("{command}: not an object: {json}")).iter().map(|(k, _)| k.as_str()).collect();
            let doc = documented(&js, command);
            for key in &sent {
                if !doc.iter().any(|(k, _)| k == key) {
                    wrong.push(format!("{command} sends `{key}`, which its type doesn't have"));
                }
            }
            for (key, optional) in &doc {
                if !optional && !sent.contains(&key.as_str()) {
                    wrong.push(format!("{command}'s type has `{key}`, which it doesn't send (mark it `{key}?` if it may be absent)"));
                }
            }
        }
        assert!(wrong.is_empty(), "dictionaries.js and library.rs disagree:\n{}", wrong.join("\n"));
    }

    #[test]
    fn a_built_in_module_is_added_to_plover_and_edited_as_commits() {
        let b = Bench::new("module");
        let list = b.library.list(Theory::Plover).unwrap();
        assert!(list.contains(r#""emily-symbols.py""#), "offered in Add: {list}");
        let stack = r#"[{"file": "emily-symbols.py", "enabled": true}, {"file": "commands.json", "enabled": true}, {"file": "main.json", "enabled": true}]"#;
        b.library.set_stack(Theory::Plover, stack, None).unwrap();
        assert_eq!(b.stroke("SKWH-FR"), text("!"));
        // No locks (search-engine.md §6): a symbol's text changes like any other.
        b.edit("emily-symbols.py", Edit::Change { key: "SKWH-FR", expected: "{^} ! {^}", stroke: "SKWH-FR", translation: "{^}bang{^}" }).unwrap();
        assert_ne!(b.stroke("SKWH-FR"), text("!"));
        b.library.undo(Theory::Plover, "emily-symbols.py").unwrap();
        b.edit("emily-symbols.py", Edit::Change { key: "SKWH-FR", expected: "{^} ! {^}", stroke: "SKWH-FRD", translation: "{^} ! {^}" }).unwrap();
        assert_eq!(b.stroke("SKWH-FRD"), text("!"));
        let listed = b.library.entries(Theory::Plover, "emily-symbols.py", "SKWH-FRD", 0, 5).unwrap();
        assert!(listed.contains(r#""status":"added""#) && listed.contains(r#""kind":"punctuation","label":"!""#), "{listed}");
        b.library.undo(Theory::Plover, "emily-symbols.py").unwrap();
        assert_eq!(b.stroke("SKWH-FR"), text("!"));
        assert!(b.library.history(Theory::Plover, "emily-symbols.py", 10).unwrap().contains(r#""undone":true"#));
    }

    #[test]
    fn user_json_is_created_and_wins() {
        let b = Bench::new("user");
        assert!(!b.dir.join("plover/user.json").exists());
        b.edit("user.json", Edit::Add { stroke: "KAT", translation: "kitten" }).unwrap();
        assert_eq!(b.stroke("KAT"), text(" kitten"));
        let listed = b.library.entries(Theory::Plover, "main.json", "cat", 0, 10).unwrap();
        assert!(listed.contains(r#""shadowedBy":"user.json""#), "{listed}");
    }

    #[test]
    fn reveal_path_creates_missing_user_json_without_overwriting() {
        let b = Bench::new("reveal-user");
        let user_path = b.dir.join("plover/user.json");
        assert!(!user_path.exists());

        let revealed = b.library.reveal_path(Theory::Plover, "user.json").unwrap();
        assert_eq!(revealed, user_path);
        assert!(user_path.exists());
        let parsed = plover_backend::dictionary::JsonDictionary::load(&user_path, plover_backend::dictionary::Notation::PLOVER).unwrap();
        assert_eq!(parsed.len(), 0);

        // Existing user.json content is preserved on subsequent reveal_path calls.
        std::fs::write(&user_path, "{\"KAT\": \"mine\"}\n").unwrap();
        b.library.reveal_path(Theory::Plover, "user.json").unwrap();
        assert_eq!(std::fs::read_to_string(&user_path).unwrap(), "{\"KAT\": \"mine\"}\n");

        // A missing non-user.json file in the stack is not created by reveal_path.
        std::fs::remove_file(b.dir.join("plover/commands.json")).unwrap();
        let commands_path = b.library.reveal_path(Theory::Plover, "commands.json").unwrap();
        assert!(!commands_path.exists());
    }

    #[test]
    fn order_and_switches_apply_at_once() {
        let b = Bench::new("order");
        b.edit("user.json", Edit::Add { stroke: "KAT", translation: "kitten" }).unwrap();
        let set = |json: &str| b.library.set_stack(Theory::Plover, json, None).unwrap();
        set(r#"[{"file":"main.json","enabled":true},{"file":"user.json","enabled":true}]"#);
        assert_eq!(b.stroke("KAT"), text(" cat"));
        set(r#"[{"file":"main.json","enabled":false},{"file":"user.json","enabled":true}]"#);
        assert_eq!(b.stroke("KAT"), text(" kitten"));
        set("[]");
        assert_eq!(b.translator.status().state, LoadState::Ready);
        assert_eq!(b.stroke("TKOG"), text(" TKOG"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn names_that_differ_in_capitals_are_two_files() {
        let b = Bench::new("capitals");
        let other = b.dir.join("plover/Main.json");
        std::fs::write(&other, "{}").unwrap();
        assert!(b.library.rename(Theory::Plover, "main.json", "Main.json").is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "{}", "a rename wrote over another file");
    }

    #[test]
    fn edits_are_commits_and_the_file_stays_as_it_was() {
        let b = Bench::new("overlay");
        let original = std::fs::read(b.dir.join("plover/main.json")).unwrap();
        b.edit("main.json", Edit::Delete { key: "KAT", expected: "cat" }).unwrap();
        b.edit("main.json", Edit::Change { key: "TKOG", expected: "dog", stroke: "TKOG", translation: "hound" }).unwrap();
        b.edit("main.json", Edit::Add { stroke: "HAOEU", translation: "hi" }).unwrap();
        assert_eq!(std::fs::read(b.dir.join("plover/main.json")).unwrap(), original, "the file was written");
        assert_eq!(b.stroke("TKOG"), text(" hound"));
        assert_eq!(b.stroke("HAOEU"), text(" hi"));
        assert_eq!(b.stroke("KAT"), text(" KAT"), "deleted");

        let listed = b.library.entries(Theory::Plover, "main.json", "", 0, 10).unwrap();
        assert!(listed.contains(r#""key":"HAOEU","translation":"hi","valid":true,"shadowedBy":"","status":"added""#), "{listed}");
        assert!(listed.contains(r#""translation":"hound","valid":true,"shadowedBy":"","status":"changed""#), "{listed}");
        assert!(!listed.contains(r#""cat""#), "{listed}");
        let diff = b.library.diff(Theory::Plover, "main.json").unwrap();
        assert!(diff.contains(r#"{"key":"KAT","base":"cat","now":null,"status":"deleted"}"#), "{diff}");

        // One entry back to the file's.
        b.library.reset_entry(Theory::Plover, "main.json", "TKOG").unwrap();
        assert_eq!(b.stroke("TKOG"), text(" dog"));
        // Undo the reset, then the add.
        b.library.undo(Theory::Plover, "main.json").unwrap();
        assert_eq!(b.stroke("TKOG"), text(" hound"));
        b.library.undo(Theory::Plover, "main.json").unwrap();
        assert_eq!(b.stroke("HAOEU"), text(" HAOEU"));
        // The whole dictionary back, and back again.
        b.library.restore_dict(Theory::Plover, "main.json").unwrap();
        assert_eq!(b.stroke("KAT"), text(" cat"));
        b.library.undo(Theory::Plover, "main.json").unwrap();
        assert_eq!(b.stroke("KAT"), text(" KAT"));
        let history = b.library.history(Theory::Plover, "main.json", 100).unwrap();
        assert!(history.contains(r#""total":8"#), "{history}");
    }

    #[test]
    fn a_changed_stroke_is_one_undo_and_an_edit_back_has_no_mark() {
        let b = Bench::new("stroke");
        b.edit("main.json", Edit::Change { key: "KAT", expected: "cat", stroke: "KATS", translation: "cat" }).unwrap();
        assert_eq!(b.stroke("KATS"), text(" cat"));
        b.library.undo(Theory::Plover, "main.json").unwrap();
        assert_eq!(b.stroke("KAT"), text(" cat"), "one undo puts back the old stroke too");
        assert_eq!(b.stroke("KATS"), text(" KATS"));

        let status = |r: Result<String, String>| r.unwrap().split(r#""status":""#).nth(1).and_then(|s| s.split('"').next()).unwrap_or("?").to_owned();
        assert_eq!(status(b.edit("main.json", Edit::Change { key: "KAT", expected: "cat", stroke: "KAT", translation: "kitten" })), "changed");
        assert_eq!(status(b.edit("main.json", Edit::Change { key: "KAT", expected: "kitten", stroke: "KAT", translation: "cat" })), "", "as in the file again");
        assert_eq!(status(b.edit("main.json", Edit::Add { stroke: "HAOEU", translation: "hi" })), "added");
    }

    #[test]
    fn a_user_json_of_edits_only_is_counted_and_copied() {
        let b = Bench::new("count");
        // No file and no edits: the copy is empty.
        b.library.duplicate(Theory::Plover, "user.json").unwrap();
        assert!(b.dir.join("plover/user-copy.json").exists());
        b.edit("user.json", Edit::Add { stroke: "KAT", translation: "kitten" }).unwrap();
        let list = b.library.list(Theory::Plover).unwrap();
        let user = list.split(r#""file":"user.json""#).nth(1).and_then(|s| s.split('}').next()).unwrap_or_default();
        assert!(user.contains(r#""count":1"#), "{list}");
    }

    #[test]
    fn a_changed_file_under_an_edit_is_an_update() {
        let b = Bench::new("update");
        b.edit("main.json", Edit::Change { key: "KAT", expected: "cat", stroke: "KAT", translation: "kitten" }).unwrap();
        assert!(b.library.updates(Theory::Plover).unwrap().contains(r#""rows":[]"#));
        // The app updates the dictionary: KAT is "cats" now.
        std::fs::write(b.dir.join("plover/main.json"), "{\n\"KAT\": \"cats\",\n\"TKOG\": \"dog\"\n}\n").unwrap();
        b.translator.set_theory_blocking(Theory::Plover);
        assert_eq!(b.stroke("KAT"), text(" kitten"), "the edit still wins");
        let updates = b.library.updates(Theory::Plover).unwrap();
        assert!(updates.contains(r#""key":"KAT","baseBefore":"cat","baseNow":"cats","mine":"kitten""#), "{updates}");
        b.library.keep_mine(Theory::Plover, "main.json", "KAT").unwrap();
        assert!(b.library.updates(Theory::Plover).unwrap().contains(r#""rows":[]"#), "asked again");
    }

    #[test]
    fn rename_keeps_the_edits_and_export_writes_them() {
        let b = Bench::new("rename");
        b.edit("main.json", Edit::Add { stroke: "HAOEU", translation: "hi" }).unwrap();
        b.library.rename(Theory::Plover, "main.json", "words").unwrap();
        assert_eq!(b.stroke("HAOEU"), text(" hi"));
        let out = b.dir.join("flat.json");
        b.library.export(Theory::Plover, "words.json", &out).unwrap();
        let flat = std::fs::read_to_string(&out).unwrap();
        assert!(flat.contains(r#""HAOEU": "hi""#) && flat.contains(r#""KAT": "cat""#), "{flat}");
        assert!(b.library.export(Theory::Plover, "words.json", &b.dir.join("plover/words.json")).is_err());
    }

    #[test]
    fn files_outside_the_stack_are_out_of_reach() {
        let b = Bench::new("reach");
        let outside = b.dir.join("other.json");
        std::fs::write(&outside, r#"{"KAT": "x"}"#).unwrap();
        let name = outside.display().to_string();
        let json = format!(r#"[{{"file":{},"enabled":true}}]"#, json::string(&name));
        assert!(b.library.set_stack(Theory::Plover, &json, None).is_err());
        assert!(b.edit("../other.json", Edit::Delete { key: "KAT", expected: "x" }).is_err());
        assert!(b.library.rename(Theory::Plover, "main.json", "../main").is_err());
        assert!(b.library.rename(Theory::Plover, "main.json", "commands.json").is_err());

        // Picked in the dialog, it can be added, removed and put back.
        b.library.add_picked(Theory::Plover, &outside).unwrap();
        assert_eq!(b.stroke("KAT"), text(" x"));
        b.library.set_stack(Theory::Plover, "[]", None).unwrap();
        b.library.set_stack(Theory::Plover, &json, None).unwrap();
    }

    #[test]
    fn a_screen_showing_an_older_stack_overwrites_nothing() {
        let b = Bench::new("older");
        let shown = StackItem::list_to_json(&b.store.stack(Theory::Plover)).to_json();
        b.library.set_stack(Theory::Plover, r#"[{"file":"main.json","enabled":true}]"#, Some(&shown)).unwrap();
        // A second screen, still showing the first stack.
        assert!(b.library.set_stack(Theory::Plover, "[]", Some(&shown)).is_err());
        assert_eq!(b.store.stack(Theory::Plover).len(), 1);
    }

    #[test]
    fn table_edits_change_a_module_and_reset_like_entries() {
        let b = Bench::new("tables");
        let stack = r#"[{"file": "emily-symbols.py", "enabled": true}, {"file": "main.json", "enabled": true}]"#;
        b.library.set_stack(Theory::Plover, stack, None).unwrap();
        let ends = |out: Vec<Output>| out.iter().any(|o| matches!(o, Output::Text(t) if t.contains('!')));
        assert!(ends(b.stroke("SKWH-FR")));
        // A new starter: every symbol moves with it, at once.
        b.library.set_tables(Theory::Plover, "emily-symbols.py", r#"[{"path":["starter"],"value":"SKWHR"}]"#).unwrap();
        assert!(ends(b.stroke("SKWHR-FR")));
        assert!(!ends(b.stroke("SKWH-FR")));
        let tables = b.library.tables(Theory::Plover, "emily-symbols.py").unwrap();
        assert!(tables.contains(r#""edits":["@[\"starter\"]"]"#) && tables.contains(r#""starter":"SKWHR""#), "{tables}");
        // The entries list is what the edited tables write, with no marks.
        let listed = b.library.entries(Theory::Plover, "emily-symbols.py", "SKWHR-FR", 0, 3).unwrap();
        assert!(listed.contains(r#""key":"SKWHR-FR""#) && !listed.contains(r#""status":"added""#), "{listed}");
        // No row rules: a symbol's text changes like any value. Tables that can't work are refused.
        b.library.set_tables(Theory::Plover, "emily-symbols.py", r#"[{"path":["symbols","FR",0],"value":"bang"}]"#).unwrap();
        b.library.undo(Theory::Plover, "emily-symbols.py").unwrap();
        assert!(b.library.set_tables(Theory::Plover, "emily-symbols.py", r#"[{"path":["starter"],"value":["S"]}]"#).is_err());
        // A symbol moved to other keys, as one undo step.
        let moved = r#"[{"path":["symbols","FR"],"remove":true},{"path":["symbols","FRD"],"value":["!","¬","↦","¡"]}]"#;
        assert!(b.library.set_tables(Theory::Plover, "emily-symbols.py", moved).is_err(), "-D is not a symbol key");
        let moved = r#"[{"path":["symbols","FR"],"remove":true},{"path":["symbols","FRL"],"value":["!","¬","↦","¡"]}]"#;
        assert!(b.library.set_tables(Theory::Plover, "emily-symbols.py", moved).is_ok());
        b.library.undo(Theory::Plover, "emily-symbols.py").unwrap();
        assert!(ends(b.stroke("SKWHR-FR")), "undo put the row back");
        // Reset, as for an entry; the history lists it.
        b.library.reset_entry(Theory::Plover, "emily-symbols.py", r#"@["starter"]"#).unwrap();
        assert!(ends(b.stroke("SKWH-FR")));
        assert!(b.library.history(Theory::Plover, "emily-symbols.py", 10).unwrap().contains(r#"@[\"starter\"]"#));
        // A moved row moves again, and back: FR → FRL → FRP → FR.
        let mv = |from: &str, to: &str| format!(r#"[{{"path":["symbols","{from}"],"remove":true}},{{"path":["symbols","{to}"],"value":["!","¬","↦","¡"]}}]"#);
        for (from, to) in [("FR", "FRL"), ("FRL", "FRP"), ("FRP", "FR")] {
            b.library.set_tables(Theory::Plover, "emily-symbols.py", &mv(from, to)).unwrap_or_else(|e| panic!("{from} → {to}: {e}"));
        }
        assert!(ends(b.stroke("SKWH-FR")), "moved back");
        assert!(!ends(b.stroke("SKWH-FRP")) && !ends(b.stroke("SKWH-FRL")));
    }

    #[test]
    fn create_rename_and_duplicate() {
        let b = Bench::new("files");
        b.library.create(Theory::Plover).unwrap();
        b.library.rename(Theory::Plover, "new-dictionary.json", "mine").unwrap();
        b.edit("mine.json", Edit::Add { stroke: "TKOG", translation: "puppy" }).unwrap();
        assert_eq!(b.stroke("TKOG"), text(" puppy"));
        b.library.duplicate(Theory::Plover, "mine.json").unwrap();
        assert!(b.dir.join("plover/mine-copy.json").exists());
    }

    #[test]
    fn extra_folder_files_auto_detect_unchecked_and_outside_ignored() {
        let b = Bench::new("extras");
        std::fs::write(b.dir.join("plover/extra.json"), r#"{"KAT": "extra"}"#).unwrap();
        std::fs::write(b.dir.join("outside.json"), r#"{"KAT": "out"}"#).unwrap();

        let listed = b.library.list(Theory::Plover).unwrap();
        assert!(listed.contains(r#""file":"extra.json""#) && listed.contains(r#""enabled":false"#), "{listed}");
        assert!(!listed.contains("outside.json"), "{listed}");
        assert_eq!(b.stroke("KAT"), text(" cat"), "unchecked folder extra must not load yet");

        // Removing the extra keeps it out of the stack on the next list, offered in `available` instead.
        let default_stack = StackItem::list_to_json(&Theory::Plover.default_stack()).to_json();
        b.library.set_stack(Theory::Plover, &default_stack, None).unwrap();
        let after_remove = b.library.list(Theory::Plover).unwrap();
        assert!(!after_remove.contains(r#""file":"extra.json""#), "{after_remove}");
        assert!(after_remove.contains(r#""available":[""#) && after_remove.contains(r#""extra.json""#), "{after_remove}");

        // Re-enabling it at the top of the stack makes it translate immediately.
        let enabled = r#"[{"file":"extra.json","enabled":true},{"file":"user.json","enabled":true},{"file":"commands.json","enabled":true},{"file":"main.json","enabled":true}]"#;
        b.library.set_stack(Theory::Plover, enabled, None).unwrap();
        assert_eq!(b.stroke("KAT"), text(" extra"));
    }
}

mod end_to_end {
    use plover_frontend::control::{FAILED, NOTHING};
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
    const TEFT: [&str; 4] = ["KeyW", "KeyN", "KeyU", "KeyP"];

    #[test]
    fn dictionary_edits_are_commits_with_history() {
        let mut hook = Hook::new("overlay", WORDS);
        // Alone: the commit goes to userdata, and the console's engine reads it.
        let link = console(&hook);
        done(&link, "theory plover");
        done(&link, "change KAT kitty");
        let diff = done(&link, "dict diff main");
        assert!(diff.data.contains(r#""key":"KAT","base":"cat","now":"kitty""#), "{}", diff.data);
        assert!(done(&link, "search kitty").data.contains("KAT"), "the console's engine missed the edit");

        // The hook's app keeps its settings in memory, so it starts with no edits.
        hook.start_app();
        hook.wait_for(Theory::Plover);
        done(&link, "change KAT kitty");
        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "kitty", "the app didn't load the edit");
        done(&link, "dict undo main");
        hook.press(&KAT);
        assert_eq!(hook.take_typed().trim(), "cat", "undo didn't reach the engine");
        done(&link, "add TEFT test");
        done(&link, "dict restore user");
        hook.press(&TEFT);
        assert_ne!(hook.take_typed().trim(), "test", "restore didn't reach the engine");
        let log = done(&link, "dict log user");
        assert!(log.data.contains(r#""op":"reset_dict""#), "{}", log.data);
        assert_eq!(run(&link, "dict reset main KAT").code, FAILED, "KAT has no edit left");
    }

    /// `git-history.md` §6: line states, Go back, Clean up, Squash, backups and
    /// Forget, the way the History screen does them.
    #[test]
    fn history_lines_can_be_cleaned_up_and_squashed() {
        let hook = Hook::new("tidy", WORDS);
        let link = console(&hook);
        let ids = |line: &str| -> Vec<i64> {
            let log = done(&link, line);
            log.data.split(r#""id":"#).skip(1).filter_map(|s| s.split(',').next()?.parse().ok()).collect()
        };
        // What KAT writes now: "cat" is the file's own, so no edit shows.
        let kat = |want: &str| {
            let diff = run(&link, "dict diff main");
            let now = format!(r#""key":"KAT","base":"cat","now":"{want}""#);
            assert!(if want == "cat" { diff.code == NOTHING } else { diff.data.contains(&now) }, "KAT isn't {want}: {}", diff.data);
        };
        done(&link, "theory plover");
        done(&link, "change KAT kitty");
        done(&link, "change KAT kitten");
        done(&link, "dict undo main");
        done(&link, "dict restore main");
        let log = done(&link, "dict log main");
        assert!(log.data.contains(r#""dropped":true"#), "the kitty isn't dropped by the restore: {}", log.data);
        assert!(log.data.contains(r#""redoable":false"#), "{}", log.data);

        // Clean up: nothing counts any more, so every line goes; a backup brings them back.
        assert!(done(&link, "dict cleanup main --dry").message.contains("would remove 4 lines"));
        assert!(done(&link, "dict cleanup").message.contains("Backup: dict_edits-"));
        assert_eq!(run(&link, "dict log main").code, NOTHING);
        kat("cat");
        let backups = done(&link, "dict backups");
        let file = backups.data.split(r#""file":""#).nth(1).and_then(|s| s.split('"').next()).unwrap().to_owned();
        done(&link, &format!("dict backup restore {file}"));
        assert_eq!(ids("dict log main").len(), 4, "the backup's lines are back");

        // Squash: the lines up to one become one per entry; the dictionary answers the same.
        done(&link, "dict undo main"); // the restore: kitty counts again
        kat("kitty");
        let newest = ids("dict log main")[0];
        assert!(done(&link, &format!("dict squash main #{newest}")).message.contains("became 1"));
        kat("kitty");
        assert_eq!(ids("dict log main").len(), 1);

        // Go back to here, and a sitting reverted as one.
        let here = ids("dict log main")[0];
        done(&link, "change KAT cats");
        done(&link, &format!("dict goto main #{here}"));
        kat("kitty");
        done(&link, "dict revert --group 0 main");
        kat("cat");

        // A removed dictionary's history: listed, refused as a rename target, forgotten.
        done(&link, "add TEFT test");
        done(&link, "remove user");
        assert!(done(&link, "dict removed").data.contains("user.json"));
        assert!(done(&link, "dict forget user.json").message.contains("Forgot 1 line of user.json"));
        assert_eq!(run(&link, "dict removed").code, NOTHING);
    }
}
