use super::*;

#[gpui::test]
fn guest_keeps_live_buffers_and_utf16_cursors(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| {
        let account = c.new(Account::new);
        Latch::new_shared(account, w, c)
    });
    let mut snapshot = BTreeMap::from([
        ("main.mbr".into(), "fn main() {}".into()),
        ("rtl/z.sv".into(), "// 😀\nmodule top; endmodule".into()),
        ("rtl/a.svh".into(), "// header".into()),
        ("rom.hex".into(), "01 02 03".into()),
    ]);
    cx.update(|w, c| {
        view.update(c, |s, c| {
            assert!(s.is_shared_guest() && s.docs.is_empty());
            s.set_sharing(true, c);
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            assert_eq!(s.docs.len(), 3);
            assert_eq!(s.top, "top");
            let rev = s.shared_revision();
            s.select_path(Path::new(""), Path::new("rtl/z.sv"), None, w, c)
                .unwrap();
            let editor = s.docs[s.active].editor.clone();
            s.jump_to_cursor(6, w, c);
            s.set_peer_cursors(&[("rtl/z.sv".into(), "Charlie".into(), 5)], c);
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            assert_eq!(rev, s.shared_revision());
            snapshot.remove("rtl/a.svh");
            snapshot
                .get_mut("rtl/z.sv")
                .unwrap()
                .insert_str(0, "// x\n");
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            assert_eq!(s.active_cursor(c), Some(("rtl/z.sv".into(), 11)));
            assert_eq!(s.docs[s.active].editor, editor);
            assert!(s.tabs().any(|t| t.active && t.path == "rtl/z.sv"));
            assert!(!s.dirty());
            s.set_share_open(true, c);
            assert!(!s.panels().1);
            s.perform(Op::Tests, w, c);
            assert!(s.tests_visible() && !s.share_open);
            s.perform(Op::Build, w, c);
            assert_eq!(s.last_error.as_deref(), Some(LOCAL_TOOLS));
            assert!(!s.busy && !s.tests.auto);
            assert!(
                s.select_path(Path::new(""), Path::new("absent.sv"), None, w, c)
                    .is_err()
            );
            let rev = s.shared_revision();
            snapshot.insert("../escape.sv".into(), String::new());
            assert!(s.apply_shared_sources(&snapshot, w, c).is_err());
            assert_eq!(rev, s.shared_revision());
            editor.update(c, |e, c| e.replace(0..0, "// local\n", c));
        });
    });
    cx.read(|c| {
        let s = view.read(c);
        assert!(s.search_sources(c)["rtl/z.sv"].starts_with("// local\n// x\n"));
        assert!(!s.dirty());
        assert_eq!(s.shared_revision(), 3);
    });
}

#[gpui::test]
fn host_stages_remote_edits_until_save_and_checks_conflicts(cx: &mut gpui::TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let top = root.join("top.sv");
    fs::write(&top, "module top; endmodule").unwrap();
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(root.clone()), w, c));
    cx.update(|w, c| {
        view.update(c, |s, c| {
            s.tests.auto = true;
            s.set_sharing(true, c);
            let mut snapshot = s.search_sources(c);
            snapshot.insert(
                "top.sv".into(),
                "module top; /* changed */ endmodule".into(),
            );
            snapshot.insert("rtl/new.v".into(), "module sub; endmodule".into());
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            assert!(s.dirty() && !s.tests.auto && !s.busy);
            assert!(!root.join("rtl").exists());
            assert_eq!(fs::read_to_string(&top).unwrap(), "module top; endmodule");
            s.save_all(w, c).unwrap();
            assert!(!s.dirty());
            assert_eq!(fs::read_to_string(&top).unwrap(), snapshot["top.sv"]);
            assert_eq!(
                fs::read_to_string(root.join("rtl/new.v")).unwrap(),
                snapshot["rtl/new.v"]
            );
            snapshot.insert("conflict.sv".into(), "from peer".into());
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            fs::write(root.join("conflict.sv"), "local").unwrap();
            assert!(s.save_all(w, c).is_err());
            assert_eq!(
                fs::read_to_string(root.join("conflict.sv")).unwrap(),
                "local"
            );
            snapshot.remove("conflict.sv");
            snapshot.remove("top.sv");
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            assert!(!s.dirty());
            assert!(top.exists());
            assert_eq!(s.search_sources(c), snapshot);
            assert!(s.tabs().any(|t| t.active && t.path == "rtl/new.v"));
            let editor = s.docs[s.active].editor.clone();
            let text = snapshot.remove("rtl/new.v").unwrap();
            snapshot.insert("rtl/renamed.v".into(), text);
            s.apply_shared_sources(&snapshot, w, c).unwrap();
            assert_eq!(s.docs[s.active].editor, editor);
            assert!(s.tabs().any(|t| t.active && t.path == "rtl/renamed.v"));
            assert!(!root.join("rtl/renamed.v").exists());
        })
    });
}
