use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// Points `cmd` at a throwaway SSH_ASKPASS helper; the password itself only
/// travels in the child's environment, never on disk.
pub(crate) fn askpass_file() -> std::io::Result<PathBuf> {
    let path = std::env::temp_dir().join(format!(
        "server-manager-askpass-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    fs::write(
        &path,
        "#!/bin/sh\nprintf '%s\\n' \"$SERVER_MANAGER_SSH_PASS\"\n",
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(path)
}

fn askpass(cmd: &mut Command, pw: &str) -> std::io::Result<PathBuf> {
    let path = askpass_file()?;
    cmd.env("SSH_ASKPASS", &path)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("SERVER_MANAGER_SSH_PASS", pw);
    Ok(path)
}

pub(crate) fn run_cmd(
    mut cmd: Command,
    pw: Option<&str>,
    input: Option<String>,
) -> std::io::Result<Output> {
    let helper = match pw {
        Some(p) => Some(askpass(&mut cmd, p)?),
        None => None,
    };
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let res = (|| {
        let mut child = cmd.spawn()?;
        if let Some(inp) = input {
            if let Some(mut si) = child.stdin.take() {
                let _ = si.write_all(inp.as_bytes());
            }
        }
        child.wait_with_output()
    })();
    if let Some(h) = helper {
        let _ = fs::remove_file(h);
    }
    res
}

pub(crate) fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// Runs a command whose output (a database dump) is streamed straight into
/// `out` instead of being held in memory. Returns the exit status and stderr.
pub(crate) fn run_to_file(
    mut cmd: Command,
    pw: Option<&str>,
    input: Option<String>,
    out: fs::File,
) -> std::io::Result<(std::process::ExitStatus, String)> {
    let helper = match pw {
        Some(p) => Some(askpass(&mut cmd, p)?),
        None => None,
    };
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::from(out))
    .stderr(Stdio::piped());
    let res = (|| {
        let mut child = cmd.spawn()?;
        if let Some(inp) = input {
            if let Some(mut si) = child.stdin.take() {
                let _ = si.write_all(inp.as_bytes());
            }
        }
        child.wait_with_output()
    })();
    if let Some(h) = helper {
        let _ = fs::remove_file(h);
    }
    res.map(|o| (o.status, String::from_utf8_lossy(&o.stderr).to_string()))
}

/// Like `run_cmd`, but the command's input is streamed from a file.
pub(crate) fn run_from_file(
    mut cmd: Command,
    pw: Option<&str>,
    input: fs::File,
) -> std::io::Result<Output> {
    let helper = match pw {
        Some(p) => Some(askpass(&mut cmd, p)?),
        None => None,
    };
    cmd.stdin(Stdio::from(input))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let res = cmd.spawn().and_then(|c| c.wait_with_output());
    if let Some(h) = helper {
        let _ = fs::remove_file(h);
    }
    res
}

pub(crate) fn tail(s: &str, n: usize) -> String {
    let v: Vec<&str> = s.lines().collect();
    v[v.len().saturating_sub(n)..].join("\n")
}

/// The lines of a tool's output that explain a failure (error/failed lines,
/// without repeats); falls back to the last lines when none say "error".
pub(crate) fn error_lines(text: &str, n: usize) -> String {
    let mut seen: Vec<String> = vec![];
    for l in text.lines().map(str::trim) {
        let low = l.to_lowercase();
        if (low.contains("error") || low.contains("failed")) && !seen.iter().any(|x| x == l) {
            seen.push(l.chars().take(300).collect());
        }
    }
    if seen.is_empty() {
        return tail(text.trim(), n);
    }
    seen.truncate(n);
    seen.join("\n")
}
