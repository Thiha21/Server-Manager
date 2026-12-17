use crate::credentials::entry;
use crate::process::run_cmd;
use crate::proxy::{clean_proxy, load_proxy, skips_proxy};
use crate::{err, Result};
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Where to connect, and which key file (if any) to offer.
#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) dest: String,
    pub(crate) key: Option<String>,
    /// SOCKS5 proxy `host:port` to tunnel through, when switched on.
    pub(crate) proxy: Option<String>,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.dest)
    }
}

/// A key path we are willing to hand to ssh (and to rsync's -e string).
pub(crate) fn check_key(path: &str) -> Result<()> {
    if path
        .chars()
        .any(|c| c.is_control() || c == '\'' || c == '"')
    {
        return Err("The key file path contains characters that are not supported.".into());
    }
    let meta = fs::metadata(path).map_err(|_| format!("Key file not found: {path}"))?;
    if !meta.is_file() {
        return Err("The key path is not a file.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "ssh refuses a key file other users can read. Run this in a terminal, then save again: chmod 600 '{path}'"
            ));
        }
    }
    Ok(())
}

pub(crate) fn ssh_field(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(crate) fn ssh_opts(password: bool, target: &Target) -> Vec<String> {
    let mut v: Vec<String> = [
        "-o",
        if password {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
        "-o",
        "NumberOfPasswordPrompts=1",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ConnectTimeout=15",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=2",
    ]
    .map(String::from)
    .to_vec();
    if let Some(k) = target.key.as_deref() {
        // IdentitiesOnly: use just this key, not every key in the agent.
        v.extend([
            "-i".into(),
            k.to_string(),
            "-o".into(),
            "IdentitiesOnly=yes".into(),
        ]);
    }
    if let Some(p) = target.proxy.as_deref() {
        // Tunnel through a SOCKS5 proxy with the system `nc` (the address was validated on save).
        v.extend(["-o".into(), format!("ProxyCommand=nc -X 5 -x {p} %h %p")]);
    }
    v
}

/// A private folder for shared SSH connection sockets (/tmp is used because socket paths
/// must be short). Returns None when it is missing, not ours or open to others.
#[cfg(unix)]
pub(crate) fn mux_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let me = fs::metadata(std::env::var_os("HOME")?).ok()?.uid();
    let dir = PathBuf::from(format!("/tmp/.server-manager-ssh-{me}"));
    if !dir.exists() {
        fs::DirBuilder::new().mode(0o700).create(&dir).ok()?;
    }
    let meta = fs::symlink_metadata(&dir).ok()?;
    (meta.is_dir() && meta.uid() == me && meta.permissions().mode() & 0o077 == 0).then_some(dir)
}

/// ssh options for one-off commands (not the terminal): the first call opens a connection
/// that stays open for 5 minutes, later calls to the same server reuse it, and a dropped
/// connection is replaced automatically. Windows OpenSSH cannot share connections.
pub(crate) fn ssh_mux_opts(password: bool, target: &Target) -> Vec<String> {
    let mut v = ssh_opts(password, target);
    #[cfg(unix)]
    if let Some(dir) = mux_dir() {
        // Via the proxy and direct connections must not share a socket.
        let route = if target.proxy.is_some() { "p" } else { "d" };
        v.extend([
            "-o".into(),
            "ControlMaster=auto".into(),
            "-o".into(),
            format!("ControlPath={}/{route}-%C", dir.display()),
            "-o".into(),
            "ControlPersist=5m".into(),
        ]);
    }
    v
}

/// Target (`user@host` plus key file) and the saved SSH password, if any, for a server.
pub(crate) fn ssh_login(db: &Connection, id: i64) -> Result<(Target, Option<String>)> {
    let (host, login): (String, String) = db
        .query_row("SELECT host,login FROM servers WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(err)?;
    let has_pw = db
        .query_row(
            "SELECT 1 FROM settings WHERE key=?",
            [format!("pw.{id}")],
            |_| Ok(()),
        )
        .is_ok();
    let password = if has_pw {
        Some(entry(id)?.get_password().map_err(err)?)
    } else {
        None
    };
    let key = db
        .query_row(
            "SELECT value FROM settings WHERE key=?",
            [format!("key.{id}")],
            |r| r.get::<_, String>(0),
        )
        .ok();
    let (proxy_addr, proxy_on) = load_proxy(db);
    Ok((
        Target {
            dest: format!("{login}@{host}"),
            key,
            proxy: if proxy_on && !skips_proxy(db, id) && clean_proxy(&proxy_addr).is_ok() {
                Some(proxy_addr)
            } else {
                None
            },
        },
        password,
    ))
}

pub(crate) fn ssh_run(
    target: &Target,
    remote: &str,
    pw: Option<&str>,
    input: Option<String>,
) -> std::io::Result<Output> {
    let mut c = Command::new("ssh");
    c.args(ssh_mux_opts(pw.is_some(), target))
        .args(["--", target.dest.as_str(), remote]);
    run_cmd(c, pw, input)
}

/// The `-e` value rsync needs to reach a server the way this app's ssh does.
pub(crate) fn rsync_ssh(password: bool, t: &Target) -> String {
    format!(
        "ssh {}",
        ssh_mux_opts(password, t)
            .iter()
            .map(|o| if o.contains(' ') {
                format!("'{o}'")
            } else {
                o.clone()
            })
            .collect::<Vec<_>>()
            .join(" ")
    )
}

/// Sets a private key file to owner-only (chmod 600), which ssh requires.
/// Only runs when the user clicks "Fix permissions" in the server dialog.
#[tauri::command]
pub(crate) fn fix_key_permissions(path: String) -> Result<()> {
    if path.chars().any(|c| c.is_control()) || !Path::new(&path).is_absolute() {
        return Err("The key file path is not valid.".into());
    }
    let meta = fs::metadata(&path).map_err(|_| format!("Key file not found: {path}"))?;
    if !meta.is_file() {
        return Err("The key path is not a file.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(err)?;
    }
    Ok(())
}
