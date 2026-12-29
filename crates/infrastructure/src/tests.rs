//! Use cases run against the real file system, in temporary directories.

use std::fs;
use std::path::Path;

use rc_application::*;

use crate::{Archives, LocalFs, RoutedFs, Viewers};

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
        Archives
            .pack(&zip, &t.path().join("src"), &["d".into()], &mut obs)
            .unwrap(),
        1
    );
    assert!(Archives.list(&zip).unwrap().iter().any(|i| i.path == "d/f"));
    let out = t.path().join("out");
    assert_eq!(Archives.extract(&zip, "", &["d".into()], &out, &mut obs).unwrap(), 1);
    assert_eq!(read(&out.join("d/f")), "zipped");
    assert!(
        Archives.pack(&zip, t.path(), &["src".into()], &mut obs).is_err(),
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

#[test]
fn every_writable_format_round_trips_and_changes() {
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("src");
    fs::create_dir_all(src.join("d")).unwrap();
    fs::write(src.join("d/f"), "one").unwrap();
    fs::write(src.join("g"), "two").unwrap();
    let mut obs = Answer(Overwrite::All);
    let names = ["d".to_string(), "g".to_string()];
    for ext in ["zip", "tar", "tar.gz", "tar.bz2", "tar.xz", "7z"] {
        let a = t.path().join(format!("x.{ext}"));
        assert_eq!(Archives.pack(&a, &src, &names, &mut obs).unwrap(), 2, "{ext}");
        let out = t.path().join(format!("out-{ext}"));
        assert_eq!(Archives.extract(&a, "", &names, &out, &mut obs).unwrap(), 2, "{ext}");
        assert_eq!(read(&out.join("d/f")), "one", "{ext}");
        assert!(Archives.list(&a).unwrap().iter().any(|i| i.path == "d/f"), "{ext}");
        if !Archives.writable(&format!("x.{ext}")) {
            continue;
        }
        Archives.remove(&a, &["d".to_string()], &mut obs).unwrap();
        let left: Vec<_> = Archives.list(&a).unwrap().into_iter().map(|i| i.path).collect();
        assert_eq!(left, ["g"], "{ext}");
        fs::write(src.join("g"), "new").unwrap();
        Archives.add(&a, "", &src, &["g".to_string()], &mut obs).unwrap();
        Archives.add(&a, "sub", &src, &["g".to_string()], &mut obs).unwrap();
        Archives
            .extract(&a, "", &["g".to_string(), "sub".to_string()], &out, &mut obs)
            .unwrap();
        assert_eq!(
            (read(&out.join("g")), read(&out.join("sub/g"))),
            ("new".into(), "new".into()),
            "{ext}"
        );
        assert_eq!(Archives.list(&a).unwrap().len(), 2, "{ext}: replaced, not duplicated");
        fs::write(src.join("g"), "two").unwrap();
    }
    let single = t.path().join("g.gz");
    Archives.pack(&single, &src, &["g".to_string()], &mut obs).unwrap();
    let out = t.path().join("single");
    assert_eq!(
        Archives
            .extract(&single, "", &["g".to_string()], &out, &mut obs)
            .unwrap(),
        1
    );
    assert_eq!(read(&out.join("g")), "two");
}

#[test]
fn hostile_and_encrypted_archives() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let t = tempfile::tempdir().unwrap();
    let evil = t.path().join("evil.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&evil).unwrap());
    zip.start_file("../escape", SimpleFileOptions::default()).unwrap();
    zip.start_file(
        "secret",
        SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "pw"),
    )
    .unwrap();
    zip.write_all(b"hidden").unwrap();
    zip.finish().unwrap();
    let out = t.path().join("out");
    let names = ["..".to_string(), "escape".to_string(), "secret".to_string()];
    struct Password;
    impl Observer for Password {
        fn progress(&mut self, _: &Path, _: u64, _: u64) -> bool {
            true
        }
        fn conflict(&mut self, _: &Path) -> Overwrite {
            Overwrite::Yes
        }
        fn password(&mut self, _: &Path) -> Option<String> {
            Some("pw".into())
        }
    }
    Archives.extract(&evil, "", &names, &out, &mut Password).unwrap();
    assert_eq!(read(&out.join("secret")), "hidden");
    assert!(!t.path().join("escape").exists());
    assert!(
        Archives
            .extract(&evil, "", &names, &out, &mut Answer(Overwrite::Yes))
            .is_err(),
        "no password"
    );
}

#[test]
fn viewers_decode() {
    use rc_domain::Preview;
    let table = |n: &str, d: &[u8]| match Viewers.preview(n, d) {
        Some(Ok(Preview::Table(rows))) => rows,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        table("a.csv", b"a,b\r\n\"x,\"\"y\",2\n"),
        [vec!["a", "b"], vec!["x,\"y", "2"]]
    );
    // One field "NAME" of width 3; the second record is marked deleted.
    let mut dbf = vec![0u8; 32];
    (dbf[0], dbf[4], dbf[8], dbf[10]) = (3, 2, 65, 4);
    let mut field = [0u8; 32];
    field[..4].copy_from_slice(b"NAME");
    (field[11], field[16]) = (b'C', 3);
    dbf.extend(field);
    dbf.extend(b"\r ab *cd ");
    assert_eq!(table("a.DBF", &dbf), [vec!["NAME"], vec!["ab"]]);
    let mut png = Vec::new();
    image::RgbImage::from_pixel(4, 2, image::Rgb([9, 8, 7]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    assert!(matches!(
        Viewers.preview("p.png", &png),
        Some(Ok(Preview::Image { .. }))
    ));
    assert!(matches!(Viewers.preview("p.png", b"junk"), Some(Err(_))));
    assert!(Viewers.preview("a.txt", b"x").is_none());
    for junk in ["x.dbf", "x.xlsx", "x.docx", "x.pcx"] {
        assert!(matches!(Viewers.preview(junk, b"junk"), Some(Err(_))), "{junk}");
    }
}

#[test]
fn commander_link_copies_both_ways() {
    use rc_application::{FileSystem, Link};
    let t = tempfile::tempdir().unwrap();
    let (near, far) = (t.path().join("near"), t.path().join("far"));
    fs::create_dir_all(far.join("sub")).unwrap();
    fs::create_dir_all(&near).unwrap();
    let big: Vec<u8> = (0..700_000u32).map(|i| i as u8).collect();
    fs::write(far.join("sub/big"), &big).unwrap();
    let (request_in, request_out) = std::io::pipe().unwrap();
    let (reply_in, reply_out) = std::io::pipe().unwrap();
    let server = std::thread::spawn(move || crate::serve(request_in, reply_out));
    let linked = RoutedFs::default();
    linked.attach("test", reply_in, request_out, None).unwrap();
    // `/tmp/x` stays as it is; `C:\x` travels as `drive-C/x`.
    let mut remote = linked.root();
    for part in far.components() {
        match part {
            std::path::Component::Normal(c) => remote.push(c),
            std::path::Component::Prefix(p) => {
                let drive = p
                    .as_os_str()
                    .to_string_lossy()
                    .chars()
                    .find(char::is_ascii_alphabetic)
                    .unwrap();
                remote.push(format!("drive-{drive}"));
            }
            _ => {}
        }
    }
    let mut obs = Answer(Overwrite::All);
    let copy = |src: std::path::PathBuf, dest: &Path, move_files, obs: &mut Answer| {
        transfer(
            &linked,
            Transfer {
                sources: &[src],
                dest,
                move_files,
                confirm_overwrite: true,
            },
            obs,
        )
        .unwrap()
    };
    assert_eq!(linked.list(&remote).unwrap().len(), 1);
    copy(remote.join("sub"), &near, false, &mut obs);
    assert_eq!(fs::read(near.join("sub/big")).unwrap(), big);
    fs::write(near.join("up"), "hello").unwrap();
    copy(near.join("up"), &remote, true, &mut obs);
    assert_eq!(read(&far.join("up")), "hello");
    assert!(!near.join("up").exists());
    linked.write(&remote.join("up"), b"edited").unwrap();
    assert_eq!(linked.read(&remote.join("up"), 3).unwrap(), (b"edi".to_vec(), true));
    delete(&linked, &[remote.join("sub")], &mut obs).unwrap();
    assert!(!far.join("sub").exists());
    linked.disconnect();
    assert!(linked.list(&remote).is_err());
    server.join().unwrap().unwrap();
    assert!(linked.connect("-oProxyCommand=x").is_err());
}

#[test]
fn sync_fills_both_sides_and_never_deletes() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    fs::create_dir_all(a.join("only/deep")).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(a.join("only/deep/x"), "1").unwrap();
    fs::write(b.join("y"), "2").unwrap();
    let plan = sync_plan(&LocalFs, &a, &b, &mut Answer(Overwrite::No)).unwrap();
    assert_eq!(
        plan,
        [
            (a.join("only/deep/x"), b.join("only/deep/x")),
            (b.join("y"), a.join("y"))
        ]
    );
    assert_eq!(
        largest_files(&LocalFs, t.path(), 1, &mut Answer(Overwrite::No)).len(),
        1
    );
}

/// RAR, LZH, CAB, ISO and CPIO go through libarchive; CPIO is the one it can also create.
#[test]
fn reads_through_bsdtar() {
    let program = if cfg!(any(windows, target_os = "macos")) {
        "tar"
    } else {
        "bsdtar"
    };
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("d")).unwrap();
    fs::write(t.path().join("d/f"), "external").unwrap();
    let made = std::process::Command::new(program)
        .args(["--format", "cpio", "-cf", "x.cpio", "d"])
        .current_dir(t.path())
        .status();
    if !made.is_ok_and(|s| s.success()) {
        assert!(std::env::var_os("CI").is_none(), "{program} must be present in CI");
        return;
    }
    let a = t.path().join("x.cpio");
    assert!(Archives
        .list(&a)
        .unwrap()
        .iter()
        .any(|i| i.path == "d/f" && i.size == 8));
    let out = t.path().join("out");
    let n = Archives
        .extract(&a, "", &["d".into()], &out, &mut Answer(Overwrite::All))
        .unwrap();
    assert_eq!((n, read(&out.join("d/f"))), (1, "external".into()));
    assert!(!Archives.writable("x.cpio"));
}

#[test]
fn legacy_documents() {
    use rc_domain::Preview;
    let record = |op: u16, body: &[u8]| [&op.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), body].concat();
    let mut wk1 = record(0, &[4, 4]);
    wk1[0..4].copy_from_slice(&[0, 0, 2, 0]);
    wk1.extend(record(0x0f, b"\xff\0\0\0\0'Total\0"));
    wk1.extend(record(0x0d, &[0xff, 1, 0, 0, 0, 42, 0]));
    wk1.extend(record(1, &[]));
    assert_eq!(
        Viewers.preview("a.wk1", &wk1),
        Some(Ok(Preview::Table(vec![vec!["Total".into(), "42".into()]])))
    );
    assert_eq!(
        Viewers.preview("a.ws", b"Hell\xef \x02bold\x02\r\n\x1a\x1a"),
        Some(Ok(Preview::Text("Hello bold\n".into())))
    );
    let mut wp = b"\xffWPC".to_vec();
    wp.extend(16u32.to_le_bytes());
    wp.resize(16, 0);
    wp.extend(b"Dear\x80Sir\xc3\x01\x02\xc3!\x0a");
    assert_eq!(
        Viewers.preview("a.wp", &wp),
        Some(Ok(Preview::Text("Dear Sir!\n".into())))
    );
}
