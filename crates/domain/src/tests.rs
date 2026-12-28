use super::*;

fn panel(names: &[(&str, bool, u64)]) -> Panel {
    let mut p = Panel::new("/x".into());
    p.set_entries(names.iter().map(|&(n, d, s)| Entry::new(n, d, s)).collect());
    p
}

fn names(p: &Panel) -> Vec<&str> {
    p.entries().iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn masks() {
    assert!(matches_mask("*.rs", "Main.RS"));
    assert!(matches_mask("a?c;*.txt", "abc"));
    assert!(matches_mask("*.*", "Makefile"));
    assert!(matches_mask("*a*b", "xaxxab"));
    assert!(!matches_mask("*.rs", "a.rsx"));
    assert!(!matches_mask("", "a"));
}

#[test]
fn sorting_keeps_parent_and_dirs_first() {
    let mut p = panel(&[("b.a", false, 1), ("..", true, 0), ("z", true, 0), ("a.z", false, 9)]);
    assert_eq!(names(&p), ["..", "z", "a.z", "b.a"]);
    p.sort = SortMode::Extension;
    p.set_entries(p.entries().to_vec());
    assert_eq!(names(&p), ["..", "z", "b.a", "a.z"]);
    p.sort = SortMode::Size;
    p.set_entries(p.entries().to_vec());
    assert_eq!(names(&p), ["..", "z", "a.z", "b.a"]);
}

#[test]
fn selection_and_targets() {
    let mut p = panel(&[("..", true, 0), ("a.c", false, 2), ("b.h", false, 3)]);
    assert!(p.targets().is_empty(), "'..' is never a target");
    p.toggle_current();
    assert_eq!(p.selection_stats(), (0, 0));
    p.select_mask("*.c", true);
    assert_eq!(p.selection_stats(), (1, 2));
    p.invert_selection();
    assert_eq!(p.targets()[0].name, "b.h");
    assert!(p.quick_search("B."));
    assert_eq!(p.current().unwrap().name, "b.h");
}

#[test]
fn compare_marks_missing_and_newer() {
    let a = [Entry::new("same", false, 1), Entry::new("only", false, 1)];
    let b = [Entry::new("same", false, 1)];
    assert_eq!(differing(&a, &b), ["only"]);
    assert!(differing(&b, &a).is_empty());
}

#[test]
fn command_history() {
    let mut c = CommandLine::default();
    for s in ["one", "two"] {
        c.set(s);
        c.submit();
    }
    c.recall(-1);
    assert_eq!(c.text(), "two");
    c.recall(-1);
    assert_eq!(c.text(), "one");
    c.recall(1);
    c.recall(1);
    assert_eq!(c.text(), "");
}

#[test]
fn menu_and_associations() {
    let menu = parse_menu("# c\nb: Build\n    make !.!\n    echo done\nx: Exit\n");
    assert_eq!(menu.len(), 2);
    assert_eq!(menu[0].commands, ["make !.!", "echo done"]);
    assert_eq!(
        association_for("*.txt: less !.!\n", "A.TXT").as_deref(),
        Some("less !.!")
    );
    assert_eq!(association_for("*.txt: less", "a.md"), None);
    let q = |s: &str| format!("'{s}'");
    assert_eq!(
        expand_placeholders("cp !.! !.bak !! !\\", "a!.c", "/d", q),
        "cp 'a!.c' 'a!'.bak ! '/d'"
    );
}

#[test]
fn editor_round_trip_and_blocks() {
    let mut t = TextBuffer::new("one\r\ntwo\r\nthree");
    assert_eq!(t.contents(), "one\r\ntwo\r\nthree");
    t.block = (Some(0), Some(0));
    t.move_to(2, 0);
    t.move_block();
    assert_eq!(t.contents(), "two\r\none\r\nthree");
    assert_eq!(t.replace_all("O", "oo"), 2);
    assert_eq!(t.contents(), "twoo\r\noone\r\nthree");
    t.undo();
    t.undo();
    assert_eq!(t.contents(), "one\r\ntwo\r\nthree");
    t.move_to(0, 0);
    assert!(t.find("TW"));
    assert_eq!((t.row, t.col), (1, 2));
}
