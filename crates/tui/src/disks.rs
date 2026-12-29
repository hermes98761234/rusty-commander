//! Format, copy and label removable disks.

use std::path::PathBuf;

use rc_application::{transfer, Disk, OpError, Transfer};

use crate::app::{Action, App, Dialog, Host, Pick};

#[derive(Clone, Debug)]
pub enum DiskOp {
    Format,
    Label,
    CopyFrom,
    CopyTo(Disk),
}

fn describe(d: &Disk) -> String {
    let size = d.size as f64 / 1e9;
    let mounted = if d.mounted && !cfg!(windows) { "  (mounted)" } else { "" };
    format!("{}  {size:.1} GB  {} {}{mounted}", d.device, d.filesystem, d.model)
}

/// A whole disk and its partitions share their data.
fn overlap(a: &Disk, b: &Disk) -> bool {
    let (short, long) = if a.device.len() <= b.device.len() {
        (a, b)
    } else {
        (b, a)
    };
    let rest = long.device.strip_prefix(&short.device);
    a.device == b.device
        || (short.whole
            && !long.whole
            && rest.is_some_and(|r| r.starts_with(|c: char| !c.is_alphabetic() || c == 'p' || c == 's')))
}

impl App {
    pub fn pick_disk(&mut self, op: DiskOp) {
        let mut found = match self.disks.disks() {
            Ok(d) => d,
            Err(e) => return self.error(e),
        };
        if let DiskOp::CopyTo(source) = &op {
            found.retain(|d| !overlap(source, d));
        }
        if found.is_empty() {
            return self.message("Disks", "No suitable removable disk was found.");
        }
        let title = match op {
            DiskOp::Format => "Format diskette",
            DiskOp::Label => "Label disk",
            DiskOp::CopyFrom => "Copy diskette: source",
            DiskOp::CopyTo(_) => "Copy diskette: destination",
        };
        let items = found.iter().map(describe).collect();
        self.list(title, items, 0, Pick::Disk(op, found));
    }

    pub fn disk_picked(&mut self, op: DiskOp, disk: Disk) {
        // Linux does not unmount for us, and writing under a mounted file system destroys it.
        let written = !matches!(op, DiskOp::CopyFrom);
        if written && disk.mounted && !cfg!(windows) {
            return self.error(format!("{} is mounted. Unmount it first.", disk.device));
        }
        match op {
            DiskOp::CopyFrom => self.pick_disk(DiskOp::CopyTo(disk)),
            DiskOp::Label => {
                let prompt = format!("New name for {}:", disk.device);
                self.input("Label disk", prompt, "", Action::DiskLabel(disk));
            }
            DiskOp::Format => {
                let prompt = format!("Volume name for {}:", disk.device);
                self.input("Format", prompt, "DISK", Action::DiskFormatName(disk));
            }
            DiskOp::CopyTo(source) => {
                let prompt = format!(
                    "Everything on {} is replaced by {}. Type YES:",
                    disk.device, source.device
                );
                self.input("Copy diskette", prompt, "", Action::DiskCopy(source, disk));
            }
        }
    }

    /// The disk may have been swapped while a dialog was open.
    fn still_there(&mut self, disk: &Disk) -> bool {
        let same = self.disks.disks().is_ok_and(|now| now.iter().any(|d| d == disk));
        if !same {
            self.dialog = Some(Dialog::Message {
                title: "Disks".into(),
                text: format!("{} has changed. Nothing was done.", disk.device),
                error: true,
            });
        }
        same
    }

    pub fn disk_action(&mut self, action: Action, value: &str, host: &mut dyn Host) {
        let result = match action {
            Action::DiskFormatName(disk) => {
                let prompt = format!("ERASES everything on {}. Type YES:", disk.device);
                return self.input("Format", prompt, "", Action::DiskFormat(disk, value.to_string()));
            }
            Action::DiskFormat(disk, label) => {
                if value != "YES" || !self.still_there(&disk) {
                    return;
                }
                host.begin("Formatting");
                self.disks.format(&disk, &label)
            }
            Action::DiskLabel(disk) => {
                if !self.still_there(&disk) {
                    return;
                }
                self.disks.label(&disk, value)
            }
            Action::DiskCopy(from, to) => {
                if value != "YES" || !self.still_there(&from) || !self.still_there(&to) {
                    return;
                }
                host.begin("Copying disk");
                let path = PathBuf::from(&from.device);
                match self
                    .disks
                    .copy(&from, &to, &mut |done| host.progress(&path, done, from.size))
                {
                    // No raw access on this system: copy the files.
                    Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
                        return self.copy_volume(&from, &to, host)
                    }
                    other => other,
                }
            }
            _ => return,
        };
        match result {
            Ok(()) => self.message("Disks", "Done."),
            Err(e) => self.error(e),
        }
        self.reload();
    }

    fn copy_volume(&mut self, from: &Disk, to: &Disk, host: &mut dyn Host) {
        let root = |d: &Disk| PathBuf::from(format!("{}\\", d.device));
        let sources: Vec<PathBuf> = match self.fs.list(&root(from)) {
            Ok(list) => list.iter().map(|e| root(from).join(&e.name)).collect(),
            Err(e) => return self.error(e),
        };
        host.begin("Copying files");
        let job = Transfer {
            sources: &sources,
            dest: &root(to),
            move_files: false,
            confirm_overwrite: true,
        };
        let result: Result<_, OpError> = transfer(self.fs.as_ref(), job, host);
        match result {
            Ok(_) => self.message("Disks", "The files were copied."),
            Err(e) => self.error(e),
        }
        self.reload();
    }
}
