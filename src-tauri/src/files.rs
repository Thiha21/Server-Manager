use crate::process::{quote, run_cmd};
use crate::ssh::{ssh_login, ssh_mux_opts, ssh_run, Target};
use crate::storage::{log_activity, Store};
use crate::{err, Result};
use serde::Serialize;
use std::fs;
use std::process::Command;
use tauri::State;

#[derive(Serialize, Debug, PartialEq)]
pub(crate) struct RemoteEntry {
    pub(crate) name: String,
    /// "dir", "file" or "other"
    pub(crate) kind: String,
    pub(crate) size: u64,
    pub(crate) mtime: i64,
    pub(crate) mode: String,
    pub(crate) link: bool,
}

#[derive(Serialize)]
pub(crate) struct RemoteDir {
    pub(crate) path: String,
    pub(crate) entries: Vec<RemoteEntry>,
    pub(crate) truncated: bool,
}

const LIST_LIMIT: usize = 5000;

pub(crate) fn remote_path_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 4096 && !p.chars().any(|c| c.is_control())
}

/// Parses `pwd -P` + NUL-separated `find -printf '%y\t%Y\t%s\t%T@\t%m\t%f\0'` output.
pub(crate) fn parse_listing(raw: &[u8]) -> Result<RemoteDir> {
    let nl = raw
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("Unexpected reply from the server.")?;
    let path = String::from_utf8_lossy(&raw[..nl]).to_string();
    let mut entries = vec![];
    let mut truncated = false;
    for rec in raw[nl + 1..].split(|&b| b == 0).filter(|r| !r.is_empty()) {
        if entries.len() >= LIST_LIMIT {
            truncated = true;
            break;
        }
        let text = String::from_utf8_lossy(rec);
        let mut f = text.splitn(6, '\t');
        let (Some(y), Some(ty), Some(size), Some(mt), Some(mode), Some(name)) =
            (f.next(), f.next(), f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let link = y == "l";
        let kind = match (y, ty) {
            ("d", _) | ("l", "d") => "dir",
            ("f", _) | ("l", "f") => "file",
            _ => "other",
        };
        entries.push(RemoteEntry {
            name: name.to_string(),
            kind: kind.into(),
            size: size.parse().unwrap_or(0),
            mtime: mt
                .split('.')
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            mode: mode.to_string(),
            link,
        });
    }
    Ok(RemoteDir {
        path,
        entries,
        truncated,
    })
}

/// Lists one folder on the server (empty path = the login user's home).
#[tauri::command]
pub(crate) async fn fs_list(store: State<'_, Store>, id: i64, path: String) -> Result<RemoteDir> {
    let (target, pw) = ssh_login(&store.db()?, id)?;
    let cd = if path.trim().is_empty() {
        "cd".to_string()
    } else if remote_path_ok(&path) {
        format!("cd -- {}", quote(&path))
    } else {
        return Err("That folder path is not valid.".into());
    };
    let script = format!(
        "{cd} && pwd -P && find . -mindepth 1 -maxdepth 1 -printf '%y\\t%Y\\t%s\\t%T@\\t%m\\t%f\\0' | head -z -n {}",
        LIST_LIMIT + 1
    );
    let remote = format!("timeout 20 sh -c {}", quote(&script));
    let out = tauri::async_runtime::spawn_blocking(move || {
        ssh_run(&target, &remote, pw.as_deref(), None)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if e.is_empty() {
            "Could not open that folder.".into()
        } else {
            e
        });
    }
    parse_listing(&out.stdout)
}

fn scp_command(target: &Target, password: bool) -> Command {
    let mut c = Command::new("scp");
    c.args(["-r", "-p", "-q"])
        .args(ssh_mux_opts(password, target));
    c
}

pub(crate) fn clean_name(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains('/') && !n.chars().any(|c| c.is_control())
}

/// Copies a file or folder from the server into a local folder.
/// Returns Err("EXISTS:<name>") when it would replace something and `overwrite` is false.
#[tauri::command]
pub(crate) async fn fs_download(
    store: State<'_, Store>,
    id: i64,
    remote: String,
    local_dir: String,
    overwrite: bool,
) -> Result<String> {
    if !remote.starts_with('/') || !remote_path_ok(&remote) {
        return Err("Choose a file or folder on the server.".into());
    }
    let name = remote
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    if !clean_name(&name) {
        return Err("That item cannot be downloaded.".into());
    }
    let dir = fs::canonicalize(&local_dir)
        .map_err(|_| "The download folder does not exist.".to_owned())?;
    if !dir.is_dir() {
        return Err("The download folder is not a folder.".into());
    }
    let dest = dir.join(&name);
    if dest.exists() && !overwrite {
        return Err(format!("EXISTS:{name}"));
    }
    let (target, pw) = ssh_login(&store.db()?, id)?;
    let src = format!("{}:{}", target.dest, remote);
    let res = tauri::async_runtime::spawn_blocking(move || {
        let mut c = scp_command(&target, pw.is_some());
        c.arg("--").arg(src).arg(&dir);
        run_cmd(c, pw.as_deref(), None)
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("Could not run scp: {e}"))?;
    let ok = res.status.success();
    log_activity(
        &store,
        id,
        format!("download {remote} · {}", if ok { "ok" } else { "failed" }),
    );
    if !ok {
        return Err(format!(
            "Download failed. {}",
            String::from_utf8_lossy(&res.stderr).trim()
        ));
    }
    Ok(format!("Downloaded {name} to {}", dest.display()))
}

/// Copies a local file or folder into a folder on the server.
/// Returns Err("EXISTS:<name>") when it would replace something and `overwrite` is false.
#[tauri::command]
pub(crate) async fn fs_upload(
    store: State<'_, Store>,
    id: i64,
    local: String,
    remote_dir: String,
    overwrite: bool,
) -> Result<String> {
    if !remote_dir.starts_with('/') || !remote_path_ok(&remote_dir) {
        return Err("Open a folder on the server first.".into());
    }
    let src =
        fs::canonicalize(&local).map_err(|_| "That local file no longer exists.".to_owned())?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    if !clean_name(&name) {
        return Err("That item cannot be uploaded (unsupported name).".into());
    }
    let base = remote_dir.trim_end_matches('/');
    let (target, pw) = ssh_login(&store.db()?, id)?;
    if !overwrite {
        let probe = format!(
            "[ -e {} ] && echo EXISTS || true",
            quote(&format!("{base}/{name}"))
        );
        let (t, p) = (target.clone(), pw.clone());
        let out = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&t, &format!("sh -c {}", quote(&probe)), p.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        if !out.status.success() {
            return Err(format!(
                "Could not check the server. {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        if String::from_utf8_lossy(&out.stdout).contains("EXISTS") {
            return Err(format!("EXISTS:{name}"));
        }
    }
    let dest = format!("{}:{}/", target.dest, base);
    let res = tauri::async_runtime::spawn_blocking(move || {
        let mut c = scp_command(&target, pw.is_some());
        c.arg("--").arg(&src).arg(dest);
        run_cmd(c, pw.as_deref(), None)
    })
    .await
    .map_err(err)?
    .map_err(|e| format!("Could not run scp: {e}"))?;
    let ok = res.status.success();
    log_activity(
        &store,
        id,
        format!(
            "upload {name} to {base} · {}",
            if ok { "ok" } else { "failed" }
        ),
    );
    if !ok {
        return Err(format!(
            "Upload failed. {}",
            String::from_utf8_lossy(&res.stderr).trim()
        ));
    }
    Ok(format!("Uploaded {name} to {base}/"))
}
