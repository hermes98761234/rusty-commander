//! Use cases run against the real file system, in temporary directories.

use std::fs;
use std::path::Path;

use rc_application::*;

use crate::{LocalFs, ZipArchiver};

struct Answer(Overwrite);

impl Observer for Answer {
    fn progress(&mut self, _: &Path, _: u64, _: u64) -> bool {
        true
    }
    fn conflict(&mut self, _: &Path) -> Overwrite {
        self.0
    }
}

fn run(src: &[std::path::PathBuf], dest: &Path, move_files: bool, answer: Overwrite) -> Result<Report, OpError> {
    transfer(
        &LocalFs,
        Transfer {
            sources: src,
            dest,
            move_files,
            confirm_overwrite: true,
        },
        &mut Answer(answer),
    )
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap()
}

#[test]
fn copy_tree_and_refuse_self() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(a.join("sub")).unwrap();
    fs::write(a.join("sub/f"), "data").unwrap();
    assert_eq!(run(std::slice::from_ref(&a), &b, false, Overwrite::No).unwrap().done, 1);
    assert_eq!(read(&b.join("sub/f")), "data");
    assert!(matches!(
        run(std::slice::from_ref(&a), &a.join("sub"), false, Overwrite::Yes),
        Err(OpError::IntoItself(_))
    ));
    assert!(matches!(
        run(&[a.join("sub/f")], &a.join("sub"), false, Overwrite::Yes),
        Err(OpError::SameFile(_))
    ));
    assert_eq!(read(&a.join("sub/f")), "data");
}

#[test]
fn move_keeps_sources_that_were_skipped() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(b.join("a")).unwrap();
    fs::write(a.join("clash"), "new").unwrap();
    fs::write(a.join("fresh"), "new").unwrap();
    fs::write(b.join("a/clash"), "old").unwrap();
    let r = run(std::slice::from_ref(&a), &b, true, Overwrite::No).unwrap();
    assert_eq!(r, Report { done: 1, skipped: 1 });
    assert_eq!(read(&a.join("clash")), "new", "skipped file must survive the move");
    assert_eq!(read(&b.join("a/clash")), "old");
    assert!(!a.join("fresh").exists());
    run(std::slice::from_ref(&a), &b, true, Overwrite::All).unwrap();
    assert!(!a.exists());
    assert_eq!(read(&b.join("a/clash")), "new");
}

#[cfg(unix)]
#[test]
fn delete_does_not_follow_links() {
    let t = tempfile::tempdir().unwrap();
    let (keep, doomed) = (t.path().join("keep"), t.path().join("doomed"));
    fs::create_dir_all(&keep).unwrap();
    fs::create_dir_all(&doomed).unwrap();
    fs::write(keep.join("f"), "x").unwrap();
    std::os::unix::fs::symlink(&keep, doomed.join("link")).unwrap();
    delete(&LocalFs, std::slice::from_ref(&doomed), &mut Answer(Overwrite::No)).unwrap();
    assert!(!doomed.exists());
    assert!(keep.join("f").exists());
}

#[test]
fn split_and_merge() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join("big");
    let out = t.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(&f, "0123456789").unwrap();
    assert_eq!(split(&LocalFs, &f, t.path(), 4, &mut Answer(Overwrite::No)).unwrap(), 3);
    assert_eq!(
        merge(&LocalFs, &t.path().join("big.001"), &out, &mut Answer(Overwrite::No)).unwrap(),
        3
    );
    assert_eq!(read(&out.join("big")), "0123456789");
}

#[test]
fn find_and_size() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("d/a.txt"), "Hello World").unwrap();
    fs::write(t.path().join("b.txt"), "nothing").unwrap();
    let q = FindQuery {
        mask: "*.txt".into(),
        text: "world".into(),
    };
    assert_eq!(
        find_files(&LocalFs, t.path(), &q, &mut Answer(Overwrite::No)),
        [t.path().join("d/a.txt")]
    );
    assert_eq!(dir_size(&LocalFs, t.path(), &mut Answer(Overwrite::No)), Some((18, 2)));
}

#[test]
fn zip_round_trip() {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir_all(t.path().join("src/d")).unwrap();
    fs::write(t.path().join("src/d/f"), "zipped").unwrap();
    let zip = t.path().join("x.zip");
    let mut obs = Answer(Overwrite::All);
    assert_eq!(
        ZipArchiver
            .pack(&zip, &t.path().join("src"), &["d".into()], &mut obs)
            .unwrap(),
        1
    );
    assert!(ZipArchiver.list(&zip).unwrap().iter().any(|i| i.path == "d/f"));
    let out = t.path().join("out");
    assert_eq!(ZipArchiver.extract(&zip, "", &["d".into()], &out, &mut obs).unwrap(), 1);
    assert_eq!(read(&out.join("d/f")), "zipped");
    assert!(
        ZipArchiver.pack(&zip, t.path(), &["src".into()], &mut obs).is_err(),
        "no clobber"
    );
}

#[cfg(unix)]
#[test]
fn special_files_and_edit_saves() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let fifo = t.path().join("fifo");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    assert!(
        run(&[fifo], &t.path().join("copy"), false, Overwrite::No).is_err(),
        "must not block"
    );

    let (file, link) = (t.path().join("f"), t.path().join("l"));
    fs::write(&file, "old").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    LocalFs.write(&file, b"new").unwrap();
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o700);
    LocalFs.write(&link, b"via link").unwrap();
    assert_eq!(read(&file), "via link");
    assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
}
