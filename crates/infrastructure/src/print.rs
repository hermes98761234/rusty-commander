//! Printing goes to the system's print spooler.

use std::io::{self, Write};
use std::process::{Command, Stdio};

/// Sends text to the default printer. `RCMD_PRINT` names another program reading stdin.
pub fn print(data: &[u8]) -> io::Result<()> {
    let mut command = match std::env::var("RCMD_PRINT") {
        Ok(program) => Command::new(program),
        Err(_) if cfg!(windows) => {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command", "$input | Out-Printer"]);
            c
        }
        Err(_) => Command::new("lp"),
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| io::Error::other(format!("no print command: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(data)?;
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}
