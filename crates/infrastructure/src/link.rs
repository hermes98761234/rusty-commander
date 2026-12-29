//! Commander Link: the files of another machine, over a byte stream to `rcmd --serve`
//! (normally through `ssh`, which provides authentication and encryption; nothing listens).

use std::cell::RefCell;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use rc_application::{FileSystem, Link};
use rc_domain::Entry;

use crate::local_fs::{part_path, LocalFs};

const MAGIC: &str = "RCLINK1";
const CHUNK: usize = 256 * 1024;
const MAX_FRAME: usize = 64 << 20;

#[derive(Clone, Copy)]
enum Op {
    List,
    Stat,
    IsDir,
    Same,
    Mkdir,
    Rename,
    RemoveFile,
    RemoveDir,
    ReadAt,
    Create,
    Append,
    Write,
    SetAttributes,
    Space,
}

const OPS: [Op; 14] = [
    Op::List,
    Op::Stat,
    Op::IsDir,
    Op::Same,
    Op::Mkdir,
    Op::Rename,
    Op::RemoveFile,
    Op::RemoveDir,
    Op::ReadAt,
    Op::Create,
    Op::Append,
    Op::Write,
    Op::SetAttributes,
    Op::Space,
];

#[derive(Default)]
struct Message(Vec<u8>);

impl Message {
    fn num(mut self, n: u64) -> Self {
        self.0.extend(n.to_le_bytes());
        self
    }
    fn bytes(mut self, b: &[u8]) -> Self {
        self = self.num(b.len() as u64);
        self.0.extend_from_slice(b);
        self
    }
    fn text(self, s: &str) -> Self {
        self.bytes(s.as_bytes())
    }
    fn time(self, t: Option<SystemTime>) -> Self {
        let since = t.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
        self.num(since.map_or(u64::MAX, |d| d.as_secs()))
            .num(since.map_or(0, |d| d.subsec_nanos() as u64))
    }
    fn entry(self, e: &Entry) -> Self {
        let flags = [e.is_dir, e.is_link, e.readonly, e.hidden, e.executable];
        let bits = flags.iter().enumerate().fold(0, |b, (i, &f)| b | (u64::from(f) << i));
        self.text(&e.name)
            .num(bits)
            .num(e.size)
            .time(e.modified)
            .num(e.mode.map_or(u64::MAX, u64::from))
    }
    fn send(&self, w: &mut dyn Write) -> io::Result<()> {
        w.write_all(&(self.0.len() as u32).to_le_bytes())?;
        w.write_all(&self.0)?;
        w.flush()
    }
}

struct Parser<'a>(&'a [u8]);

impl<'a> Parser<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if n > self.0.len() {
            return Err(io::Error::other("link: truncated message"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn num(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap_or_default()))
    }
    fn bytes(&mut self) -> io::Result<&'a [u8]> {
        let n = self.num()?;
        self.take(n as usize)
    }
    fn text(&mut self) -> io::Result<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|_| io::Error::other("link: name is not UTF-8"))
    }
    fn time(&mut self) -> io::Result<Option<SystemTime>> {
        let (s, n) = (self.num()?, self.num()?);
        Ok((s != u64::MAX)
            .then(|| SystemTime::UNIX_EPOCH.checked_add(Duration::new(s, n as u32 % 1_000_000_000)))
            .flatten())
    }
    fn entry(&mut self) -> io::Result<Entry> {
        let name = self.text()?.to_string();
        let bits = self.num()?;
        let size = self.num()?;
        let mut e = Entry::new(name, bits & 1 != 0, size);
        (e.is_link, e.readonly, e.hidden, e.executable) =
            (bits & 2 != 0, bits & 4 != 0, bits & 8 != 0, bits & 16 != 0);
        e.modified = self.time()?;
        let mode = self.num()?;
        e.mode = u32::try_from(mode).ok();
        Ok(e)
    }
}

fn receive(r: &mut dyn Read) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::other("link: message too large"));
    }
    let mut data = vec![0; len];
    r.read_exact(&mut data)?;
    Ok(data)
}

// ---- the far end ------------------------------------------------------------

/// The link's `/drive-C/dir` form as a path of this machine. Drives travel without their
/// colon: a `C:` component would replace the whole virtual path on a Windows client.
fn native(p: &str) -> PathBuf {
    if !cfg!(windows) {
        return PathBuf::from(p);
    }
    let p = p.trim_start_matches('/');
    match p.strip_prefix("drive-") {
        Some(rest) => {
            let (letter, tail) = rest.split_once('/').unwrap_or((rest, ""));
            PathBuf::from(format!("{letter}:/{tail}"))
        }
        None => PathBuf::from(p),
    }
}

/// `rcmd --serve`: answers requests until the other side hangs up.
pub fn serve(input: impl Read, mut output: impl Write) -> io::Result<()> {
    let mut input = BufReader::new(input);
    writeln!(output, "{MAGIC}")?;
    output.flush()?;
    loop {
        let request = match receive(&mut input) {
            Ok(r) => r,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        let reply = match answer(&request) {
            Ok(body) => Message(vec![0]).bytes(&body.0),
            Err(e) => Message(vec![1]).text(&e.to_string()),
        };
        reply.send(&mut output)?;
    }
}

fn answer(request: &[u8]) -> io::Result<Message> {
    let (&op, rest) = request.split_first().ok_or_else(|| io::Error::other("empty request"))?;
    let op = *OPS
        .get(op as usize)
        .ok_or_else(|| io::Error::other("unknown request"))?;
    let mut p = Parser(rest);
    let wire = p.text()?;
    let path = native(wire);
    let fs = LocalFs;
    let out = Message::default();
    Ok(match op {
        Op::List => {
            // On Windows the root of the link lists the drives.
            let entries = if cfg!(windows) && wire == "/" {
                fs.volumes()
                    .iter()
                    .map(|v| Entry::new(format!("drive-{}", &v.display().to_string()[..1]), true, 0))
                    .collect()
            } else {
                fs.list(&path)?
            };
            entries.iter().fold(out.num(entries.len() as u64), |m, e| m.entry(e))
        }
        Op::Stat => match fs.stat(&path) {
            Some(e) => out.num(1).entry(&e),
            None => out.num(0),
        },
        Op::IsDir => out.num(u64::from(fs.is_dir(&path) || (cfg!(windows) && wire == "/"))),
        Op::Same => out.num(u64::from(fs.same(&path, &native(p.text()?)))),
        Op::Mkdir => fs.create_dir(&path).map(|()| out)?,
        Op::Rename => fs.rename(&path, &native(p.text()?)).map(|()| out)?,
        Op::RemoveFile => fs.remove_file(&path).map(|()| out)?,
        Op::RemoveDir => fs.remove_dir(&path).map(|()| out)?,
        Op::ReadAt => {
            use std::io::{Seek, SeekFrom};
            if !std::fs::metadata(&path)?.is_file() {
                return Err(io::Error::other("not a regular file"));
            }
            let mut file = std::fs::File::open(&path)?;
            file.seek(SeekFrom::Start(p.num()?))?;
            let mut data = Vec::new();
            file.take(p.num()?.min(CHUNK as u64)).read_to_end(&mut data)?;
            out.bytes(&data)
        }
        Op::Create => fs.create_new(&path).map(|_| out)?,
        Op::Append => {
            std::fs::OpenOptions::new()
                .append(true)
                .open(&path)?
                .write_all(p.bytes()?)?;
            out
        }
        Op::Write => fs.write(&path, p.bytes()?).map(|()| out)?,
        Op::SetAttributes => {
            let readonly = p.num()? != 0;
            let mode = u32::try_from(p.num()?).ok();
            fs.set_attributes(&path, readonly, mode, p.time()?).map(|()| out)?
        }
        Op::Space => match fs.space(&path) {
            Some((free, total)) => out.num(1).num(free).num(total),
            None => out.num(0),
        },
    })
}

// ---- the near end -----------------------------------------------------------

struct Connection {
    host: String,
    input: Box<dyn BufRead>,
    output: Box<dyn Write>,
    child: Option<Child>,
    broken: bool,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(c) = &mut self.child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Connection {
    fn call(&mut self, request: &Message) -> io::Result<Vec<u8>> {
        if self.broken {
            return Err(io::Error::other("the link is down"));
        }
        let result = request.send(&mut self.output).and_then(|()| receive(&mut self.input));
        let reply = match result {
            Ok(r) => r,
            Err(e) => {
                self.broken = true;
                return Err(io::Error::other(format!("link lost: {e}")));
            }
        };
        let (&status, rest) = reply
            .split_first()
            .ok_or_else(|| io::Error::other("link: empty reply"))?;
        let mut p = Parser(rest);
        if status == 0 {
            Ok(p.bytes()?.to_vec())
        } else {
            Err(io::Error::other(p.text()?.to_string()))
        }
    }
}

type Shared = Rc<RefCell<Option<Connection>>>;

fn call(link: &Shared, op: Op, path: &str, args: impl FnOnce(Message) -> Message) -> io::Result<Vec<u8>> {
    let message = args(Message(vec![op as u8]).text(path));
    match link.borrow_mut().as_mut() {
        Some(c) => c.call(&message),
        None => Err(io::Error::other("not linked")),
    }
}

/// The local file system, plus the linked machine under a virtual root.
/// Clones share the one connection.
#[derive(Clone, Default)]
pub struct RoutedFs {
    link: Shared,
}

fn virtual_root() -> PathBuf {
    PathBuf::from(if cfg!(windows) { r"\\rcmd-link\fs\" } else { "/@link" })
}

/// The path on the other machine, if `p` lies under the virtual root.
fn remote(p: &Path) -> Option<String> {
    let rest = p.strip_prefix(virtual_root()).ok()?;
    let parts: Vec<_> = rest
        .iter()
        .map(|c| c.to_string_lossy())
        .filter(|c| c != "\\" && c != "/")
        .collect();
    Some(format!("/{}", parts.join("/")))
}

impl RoutedFs {
    /// Takes a ready pair of streams; `connect` uses this with a child process.
    pub fn attach(
        &self,
        host: &str,
        input: impl Read + 'static,
        output: impl Write + 'static,
        child: Option<Child>,
    ) -> io::Result<()> {
        let mut c = Connection {
            host: host.into(),
            input: Box::new(BufReader::new(input)),
            output: Box::new(output),
            child,
            broken: false,
        };
        // Login scripts may print before the greeting.
        let mut line = String::new();
        for _ in 0..64 {
            line.clear();
            if c.input.by_ref().take(4096).read_line(&mut line)? == 0 {
                break;
            }
            if line.trim_end() == MAGIC {
                *self.link.borrow_mut() = Some(c);
                return Ok(());
            }
        }
        Err(io::Error::other(
            "no answer from rcmd on the other side (is it installed there?)",
        ))
    }
}

impl Link for RoutedFs {
    fn root(&self) -> PathBuf {
        virtual_root()
    }

    fn host(&self) -> Option<String> {
        self.link
            .borrow()
            .as_ref()
            .filter(|c| !c.broken)
            .map(|c| c.host.clone())
    }

    fn connect(&self, host: &str) -> io::Result<()> {
        // A leading '-' would be read by ssh as an option (and could run commands).
        if host.is_empty() || host.starts_with('-') || host.contains(char::is_whitespace) {
            return Err(io::Error::other("enter a host as user@host"));
        }
        let ssh = std::env::var("RCMD_SSH").unwrap_or_else(|_| "ssh".into());
        let far = std::env::var("RCMD_REMOTE").unwrap_or_else(|_| "rcmd --serve".into());
        let mut child = detached_from_ctrl_c(&ssh)
            .args(["--", host, &far])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::other(format!("cannot start {ssh}: {e}")))?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("cannot talk to ssh"));
        };
        self.attach(host, stdout, stdin, Some(child))
    }

    fn disconnect(&self) {
        *self.link.borrow_mut() = None;
    }
}

/// Ctrl+C stops a command run from the command line; it must not drop the link as well.
/// ssh stays in the foreground group, so that it can still ask for a password.
fn detached_from_ctrl_c(program: &str) -> Command {
    #[cfg(unix)]
    {
        // An ignored signal stays ignored across exec, and ssh respects that.
        let mut c = Command::new("sh");
        c.args(["-c", r#"trap "" INT QUIT; exec "$0" "$@""#, program]);
        c
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
        let mut c = Command::new(program);
        c.creation_flags(CREATE_NEW_PROCESS_GROUP);
        c
    }
}

struct RemoteFile {
    link: Shared,
    path: String,
    offset: u64,
}

impl Read for RemoteFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let want = buf.len().min(CHUNK) as u64;
        let offset = self.offset;
        let reply = call(&self.link, Op::ReadAt, &self.path, |m| m.num(offset).num(want))?;
        let data = Parser(&reply).bytes()?;
        let n = data.len().min(buf.len());
        buf[..n].copy_from_slice(&data[..n]);
        self.offset += n as u64;
        Ok(n)
    }
}

impl Write for RemoteFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let part = &buf[..buf.len().min(CHUNK)];
        call(&self.link, Op::Append, &self.path, |m| m.bytes(part))?;
        Ok(part.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl FileSystem for RoutedFs {
    fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        let Some(r) = remote(dir) else { return LocalFs.list(dir) };
        let reply = call(&self.link, Op::List, &r, |m| m)?;
        let mut p = Parser(&reply);
        let mut out = Vec::new();
        for _ in 0..p.num()? {
            let e = p.entry()?;
            // The other side is not trusted: a name must never lead elsewhere.
            let bad = e.name.is_empty()
                || e.name == "."
                || e.name == ".."
                || e.name.contains('/')
                || (cfg!(windows) && e.name.contains(['\\', ':']));
            if !bad {
                out.push(e);
            }
        }
        Ok(out)
    }

    fn stat(&self, path: &Path) -> Option<Entry> {
        let Some(r) = remote(path) else {
            return LocalFs.stat(path);
        };
        let reply = call(&self.link, Op::Stat, &r, |m| m).ok()?;
        let mut p = Parser(&reply);
        (p.num().ok()? == 1).then(|| p.entry().ok()).flatten()
    }

    fn is_dir(&self, path: &Path) -> bool {
        let Some(r) = remote(path) else {
            return LocalFs.is_dir(path);
        };
        call(&self.link, Op::IsDir, &r, |m| m).is_ok_and(|v| Parser(&v).num().is_ok_and(|n| n == 1))
    }

    fn same(&self, a: &Path, b: &Path) -> bool {
        match (remote(a), remote(b)) {
            (None, None) => LocalFs.same(a, b),
            (Some(a), Some(b)) => call(&self.link, Op::Same, &a, |m| m.text(&b))
                .is_ok_and(|v| Parser(&v).num().is_ok_and(|n| n == 1)),
            _ => false,
        }
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        let Some(r) = remote(path) else {
            return LocalFs.create_dir(path);
        };
        call(&self.link, Op::Mkdir, &r, |m| m).map(drop)
    }

    fn copy_file(&self, from: &Path, to: &Path, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<bool> {
        if remote(from).is_none() && remote(to).is_none() {
            return LocalFs.copy_file(from, to, progress);
        }
        let meta = self.stat(from).ok_or(io::ErrorKind::NotFound)?;
        let mut input = self.open(from)?;
        let part = part_path(to);
        let result = (|| {
            let mut out = self.create_new(&part)?;
            let mut buf = vec![0u8; CHUNK];
            let mut done = 0;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                if !progress(done) {
                    return Ok(false);
                }
            }
            drop(out);
            // A link's own attributes say nothing about the file behind it.
            if !meta.is_link {
                self.set_attributes(&part, meta.readonly, meta.mode, meta.modified)?;
            }
            self.rename(&part, to)?;
            Ok(true)
        })();
        if !matches!(result, Ok(true)) {
            let _ = self.remove_file(&part);
        }
        result
    }

    fn copy_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        if remote(from).is_none() && remote(to).is_none() {
            return LocalFs.copy_link(from, to);
        }
        // Across machines a link to a file is sent as the file; a link's target may not exist there.
        self.copy_file(from, to, &mut |_| true).map(drop)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        match (remote(from), remote(to)) {
            (None, None) => LocalFs.rename(from, to),
            (Some(a), Some(b)) => call(&self.link, Op::Rename, &a, |m| m.text(&b)).map(drop),
            _ => Err(io::Error::other("across the link")),
        }
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        let Some(r) = remote(path) else {
            return LocalFs.remove_file(path);
        };
        call(&self.link, Op::RemoveFile, &r, |m| m).map(drop)
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        let Some(r) = remote(path) else {
            return LocalFs.remove_dir(path);
        };
        call(&self.link, Op::RemoveDir, &r, |m| m).map(drop)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        let Some(r) = remote(path) else {
            return LocalFs.open(path);
        };
        Ok(Box::new(RemoteFile {
            link: self.link.clone(),
            path: r,
            offset: 0,
        }))
    }

    fn create_new(&self, path: &Path) -> io::Result<Box<dyn Write>> {
        let Some(r) = remote(path) else {
            return LocalFs.create_new(path);
        };
        call(&self.link, Op::Create, &r, |m| m)?;
        Ok(Box::new(RemoteFile {
            link: self.link.clone(),
            path: r,
            offset: 0,
        }))
    }

    fn read(&self, path: &Path, limit: usize) -> io::Result<(Vec<u8>, bool)> {
        if remote(path).is_none() {
            return LocalFs.read(path, limit);
        }
        let mut data = Vec::new();
        self.open(path)?.take(limit as u64 + 1).read_to_end(&mut data)?;
        let truncated = data.len() > limit;
        data.truncate(limit);
        Ok((data, truncated))
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let Some(r) = remote(path) else {
            return LocalFs.write(path, data);
        };
        call(&self.link, Op::Write, &r, |m| m.bytes(data)).map(drop)
    }

    fn set_attributes(
        &self,
        path: &Path,
        readonly: bool,
        mode: Option<u32>,
        modified: Option<SystemTime>,
    ) -> io::Result<()> {
        let Some(r) = remote(path) else {
            return LocalFs.set_attributes(path, readonly, mode, modified);
        };
        let mode = mode.map_or(u64::MAX, u64::from);
        call(&self.link, Op::SetAttributes, &r, |m| {
            m.num(u64::from(readonly)).num(mode).time(modified)
        })
        .map(drop)
    }

    fn volumes(&self) -> Vec<PathBuf> {
        let mut out = LocalFs.volumes();
        if self.host().is_some() {
            out.push(virtual_root());
        }
        out
    }

    fn space(&self, path: &Path) -> Option<(u64, u64)> {
        let Some(r) = remote(path) else {
            return LocalFs.space(path);
        };
        let reply = call(&self.link, Op::Space, &r, |m| m).ok()?;
        let mut p = Parser(&reply);
        (p.num().ok()? == 1)
            .then(|| Some((p.num().ok()?, p.num().ok()?)))
            .flatten()
    }
}
