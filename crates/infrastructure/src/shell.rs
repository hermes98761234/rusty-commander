use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus};

/// Runs a command line in the platform shell, attached to this terminal.
pub fn run_shell(cmd: &str, cwd: &Path) -> io::Result<ExitStatus> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        Command::new("cmd").arg("/C").raw_arg(cmd).current_dir(cwd).status()
    }
    #[cfg(not(windows))]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        Command::new(shell).arg("-c").arg(cmd).current_dir(cwd).status()
    }
}

/// Quotes a file name for insertion into a shell command line.
pub fn quote(s: &str) -> String {
    let safe = |c: char| c.is_alphanumeric() || "._-/\\:+=@,".contains(c);
    if !s.is_empty() && s.chars().all(safe) && !s.starts_with('-') {
        s.to_string()
    } else if cfg!(windows) {
        // `"` cannot occur in Windows file names.
        format!("\"{s}\"")
    } else if s.starts_with('-') {
        format!("'./{}'", s.replace('\'', r"'\''"))
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}
