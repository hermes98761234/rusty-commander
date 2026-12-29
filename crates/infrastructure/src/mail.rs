//! "Send by mail": a draft with attachments in the user's own mail program. Nothing is sent
//! until the user presses Send there.

use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const OUTLOOK: &str = "$m = (New-Object -ComObject Outlook.Application).CreateItem(0); \
    $env:RCMD_FILES -split \"`n\" | ForEach-Object { [void]$m.Attachments.Add($_) }; $m.Display()";

/// `RCMD_MAIL` names another program, which gets the files as arguments.
fn mail_command(files: &[PathBuf], custom: Option<String>) -> Command {
    if let Some(program) = custom {
        let mut c = Command::new(program);
        c.args(files);
        c
    } else if cfg!(windows) {
        // The names travel in a variable, so no quoting is involved.
        let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", OUTLOOK])
            .env("RCMD_FILES", names.join("\n"));
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.args(["-a", "Mail"]).args(files);
        c
    } else {
        let mut c = Command::new("xdg-email");
        for f in files {
            c.arg("--attach").arg(f);
        }
        c
    }
}

pub fn mail(files: &[PathBuf]) -> io::Result<()> {
    let status = mail_command(files, std::env::var("RCMD_MAIL").ok())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| io::Error::other(format!("no mail program: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("the mail program failed ({status})")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_is_attached() {
        let files = [PathBuf::from("/a b"), PathBuf::from("/c'd")];
        let command = mail_command(&files, None);
        let mut seen: Vec<String> = command.get_args().map(|a| a.to_string_lossy().into()).collect();
        seen.extend(
            command
                .get_envs()
                .filter_map(|(_, v)| v.map(|v| v.to_string_lossy().into())),
        );
        let all = seen.join("\n");
        assert!(all.contains("/a b") && all.contains("/c'd"), "{all}");
    }
}
