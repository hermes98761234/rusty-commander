//! The Disk menu on real hardware. Only removable media are ever listed, and the system
//! disk is excluded even if the system calls it removable.

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

use rc_application::{Disk, DiskTool};

pub struct SystemDisks;

fn run(mut command: Command) -> io::Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| io::Error::new(e.kind(), format!("cannot run {program}: {e}")))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let why = if why.is_empty() {
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    } else {
        why
    };
    Err(io::Error::other(format!("{program}: {why}")))
}

fn command(program: &str, args: &[&str]) -> Command {
    let sbin = ["/usr/sbin", "/sbin"]
        .iter()
        .map(|d| std::path::Path::new(d).join(program))
        .find(|p| p.is_file());
    let mut c = sbin.map_or_else(|| Command::new(program), Command::new);
    c.args(args);
    c
}

/// A volume name that every formatter accepts and that is inert inside a script.
fn checked(label: &str) -> io::Result<&str> {
    let ok = (1..=11).contains(&label.len())
        && label.chars().all(|c| c.is_ascii_alphanumeric() || "_- ".contains(c))
        && !label.starts_with(['-', ' ']);
    if ok {
        Ok(label)
    } else {
        Err(io::Error::other(
            "a volume name is 1 to 11 letters, digits, spaces, '-' or '_'",
        ))
    }
}

/// `lsblk -P -b -o PATH,PKNAME,RM,TRAN,SIZE,TYPE,MOUNTPOINT,FSTYPE,MODEL`
pub(crate) fn parse_lsblk(text: &str) -> Vec<Disk> {
    let rows: Vec<Vec<(&str, &str)>> = text
        .lines()
        .map(|line| {
            let mut pairs = Vec::new();
            let mut rest = line;
            while let Some((key, tail)) = rest.split_once("=\"") {
                let Some((value, tail)) = tail.split_once('"') else {
                    break;
                };
                pairs.push((key.trim(), value));
                rest = tail;
            }
            pairs
        })
        .collect();
    let get = |r: &[(&str, &str)], k: &str| r.iter().find(|p| p.0 == k).map_or("", |p| p.1).to_string();
    let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_string();
    let parent = |r: &[(&str, &str)]| get(r, "PKNAME");
    // The top device a row belongs to.
    let root = |r: &[(&str, &str)]| {
        let p = parent(r);
        if p.is_empty() {
            name(&get(r, "PATH"))
        } else {
            p
        }
    };
    let system: Vec<String> = rows
        .iter()
        .filter(|r| {
            let m = get(r, "MOUNTPOINT");
            m == "/" || m == "[SWAP]" || m.starts_with("/boot") || m == "/usr" || m == "/var" || m == "/home"
        })
        .map(|r| root(r))
        .collect();
    rows.iter()
        .filter(|r| matches!(get(r, "TYPE").as_str(), "disk" | "part"))
        .filter(|r| !system.contains(&root(r)))
        .filter(|r| {
            // Partitions do not always carry the flags of their disk.
            let top = root(r);
            rows.iter()
                .filter(|o| name(&get(o, "PATH")) == top)
                .chain(std::iter::once(*r))
                .any(|o| get(o, "RM") == "1" || get(o, "TRAN") == "usb")
        })
        .filter_map(|r| {
            let device = get(r, "PATH");
            let own = name(&device);
            let whole = get(r, "TYPE") == "disk";
            let mounted = !get(r, "MOUNTPOINT").is_empty()
                || rows
                    .iter()
                    .any(|o| parent(o) == own && !get(o, "MOUNTPOINT").is_empty());
            let size = get(r, "SIZE").parse().ok().filter(|&s: &u64| s > 0)?;
            let model = get(r, "MODEL").trim().to_string();
            Some(Disk {
                device,
                size,
                model,
                filesystem: get(r, "FSTYPE"),
                mounted,
                whole,
            })
        })
        .collect()
}

/// `diskutil list external physical`
pub(crate) fn parse_diskutil(text: &str) -> Vec<Disk> {
    text.lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let id = *words.last()?;
            if !words.first()?.ends_with(':') || !id.starts_with("disk") || words.len() < 5 {
                return None;
            }
            let unit = words[words.len() - 2];
            let number: f64 = words[words.len() - 3].trim_start_matches(['*', '+']).parse().ok()?;
            let scale: f64 = match unit {
                "KB" => 1e3,
                "MB" => 1e6,
                "GB" => 1e9,
                "TB" => 1e12,
                _ => return None,
            };
            let whole = !id.trim_start_matches("disk").contains('s');
            Some(Disk {
                device: format!("/dev/{id}"),
                size: (number * scale) as u64,
                model: words[1..words.len() - 3].join(" "),
                filesystem: String::new(),
                // `diskutil` unmounts what it needs to.
                mounted: false,
                whole,
            })
        })
        .collect()
}

/// `LETTER|size|label|filesystem` lines from PowerShell.
pub(crate) fn parse_volumes(text: &str) -> Vec<Disk> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.trim().split('|');
            let letter = f.next()?;
            if letter.len() != 1 || !letter.chars().all(|c| c.is_ascii_alphabetic()) {
                return None;
            }
            let size = f.next()?.parse().ok().filter(|&s: &u64| s > 0)?;
            let model = f.next()?.to_string();
            let filesystem = f.next()?.to_string();
            Some(Disk {
                device: format!("{letter}:"),
                size,
                model,
                filesystem,
                mounted: true,
                whole: false,
            })
        })
        .collect()
}

fn powershell(script: &str) -> Command {
    command("powershell", &["-NoProfile", "-NonInteractive", "-Command", script])
}

impl DiskTool for SystemDisks {
    fn disks(&self) -> io::Result<Vec<Disk>> {
        if cfg!(windows) {
            let script = "Get-Volume | Where-Object DriveType -eq 'Removable' | \
                          ForEach-Object { \"$($_.DriveLetter)|$($_.Size)|$($_.FileSystemLabel)|$($_.FileSystem)\" }";
            Ok(parse_volumes(&run(powershell(script))?))
        } else if cfg!(target_os = "macos") {
            Ok(parse_diskutil(&run(command(
                "diskutil",
                &["list", "external", "physical"],
            ))?))
        } else {
            let columns = "PATH,PKNAME,RM,TRAN,SIZE,TYPE,MOUNTPOINT,FSTYPE,MODEL";
            Ok(parse_lsblk(&run(command("lsblk", &["-P", "-b", "-o", columns]))?))
        }
    }

    /// FAT32 (or FAT16 for small media), as for a diskette.
    fn format(&self, disk: &Disk, label: &str) -> io::Result<()> {
        let label = checked(label)?;
        let command = if cfg!(windows) {
            let letter = &disk.device[..1];
            powershell(&format!(
                "Format-Volume -DriveLetter {letter} -FileSystem FAT32 -NewFileSystemLabel '{label}' -Confirm:$false"
            ))
        } else if cfg!(target_os = "macos") {
            if disk.whole {
                command(
                    "diskutil",
                    &["eraseDisk", "FAT32", &label.to_uppercase(), "MBRFormat", &disk.device],
                )
            } else {
                command(
                    "diskutil",
                    &["eraseVolume", "FAT32", &label.to_uppercase(), &disk.device],
                )
            }
        } else {
            // `-I`: a whole disk without a partition table is allowed.
            let mut c = command("mkfs.vfat", if disk.whole { &["-I"] } else { &[] });
            c.args(["-n", label, &disk.device]);
            c
        };
        run(command).map(drop)
    }

    fn label(&self, disk: &Disk, label: &str) -> io::Result<()> {
        let label = checked(label)?;
        let command = if cfg!(windows) {
            let letter = &disk.device[..1];
            powershell(&format!(
                "Set-Volume -DriveLetter {letter} -NewFileSystemLabel '{label}'"
            ))
        } else if cfg!(target_os = "macos") {
            command("diskutil", &["rename", &disk.device, label])
        } else {
            let tool = match disk.filesystem.as_str() {
                "vfat" => "fatlabel",
                "exfat" => "exfatlabel",
                "ntfs" => "ntfslabel",
                "ext2" | "ext3" | "ext4" => "e2label",
                other => return Err(io::Error::other(format!("no label tool for file system '{other}'"))),
            };
            command(tool, &[&disk.device, label])
        };
        run(command).map(drop)
    }

    fn copy(&self, from: &Disk, to: &Disk, progress: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        if cfg!(windows) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        if to.size < from.size {
            return Err(io::Error::other("the destination disk is smaller than the source"));
        }
        if cfg!(target_os = "macos") {
            for d in [from, to] {
                run(command("diskutil", &["unmountDisk", &d.device]))?;
            }
        }
        let mut input = std::fs::File::open(&from.device)?;
        // No `create` and no `truncate`: the device must already exist.
        let mut output = std::fs::OpenOptions::new().write(true).open(&to.device)?;
        let mut buffer = vec![0u8; 1 << 20];
        let mut left = from.size;
        while left > 0 {
            let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let n = input.read(&mut buffer[..want])?;
            if n == 0 {
                return Err(io::Error::other("the source ended early"));
            }
            output.write_all(&buffer[..n])?;
            left -= n as u64;
            if !progress(from.size - left) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Cancelled: the destination is incomplete",
                ));
            }
        }
        output.sync_all()
    }
}
