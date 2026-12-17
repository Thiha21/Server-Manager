use crate::backup::{backup_dir, stamp, valid_stamp};
use crate::deployment::config::{load_cfg, safe_path};
use crate::deployment::deploy::DOTNET_SKIPS;
use crate::deployment::node::restart_command;
use crate::deployment::services::process_command;
use crate::process::{error_lines, run_cmd};
use crate::servers::{kind_of, svc_label};
use crate::ssh::{rsync_ssh, ssh_login, ssh_run};
use crate::storage::{log_activity, Store};
use crate::{err, Result};
use std::fs;
use std::process::Command;
use tauri::State;

/// Copies the remote folder (without node_modules) to <backup>/<server>-<service>/<time>/ on this computer.
#[tauri::command]
pub(crate) async fn backup_service(
    store: State<'_, Store>,
    id: i64,
    service: String,
) -> Result<String> {
    let kind = kind_of(&store.db()?, id, &service).unwrap_or_default();
    if !["backend", "dotnet", "xray", "ui"].contains(&kind.as_str()) {
        return Err("Backup is available for API, UI and Xray services only.".into());
    }
    let (target, ssh_pw, cfg, label, server) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let cfg = load_cfg(&db, id, &service)?;
        let server: String = db
            .query_row("SELECT name FROM servers WHERE id=?", [id], |r| r.get(0))
            .map_err(err)?;
        (t, p, cfg, svc_label(&db, id, &service), server)
    };
    let remote = cfg.remote.trim().trim_end_matches('/').to_string();
    if !safe_path(&remote, true) {
        return Err(
            "Set the remote folder first: use an absolute path (letters, digits . _ - /).".into(),
        );
    }
    let parent = backup_dir(&cfg.backup, &server, &label)?;
    fs::create_dir_all(&parent).map_err(|e| format!("Could not create the backup folder: {e}"))?;
    let dest = parent.join(stamp());
    // create_dir (not _all) so an existing copy is never mixed with a new one.
    fs::create_dir(&dest).map_err(|e| format!("Could not create {}: {e}", dest.display()))?;
    let (t, pw, d, r) = (target.clone(), ssh_pw.clone(), dest.clone(), remote.clone());
    let run = tauri::async_runtime::spawn_blocking(move || {
        let mut c = Command::new("rsync");
        c.args([
            "-rltpz",
            "--human-readable",
            "--stats",
            "--exclude=node_modules",
            "-e",
        ])
        .arg(rsync_ssh(pw.is_some(), &t))
        .arg(format!("{t}:{r}/"))
        .arg(format!("{}/", d.display()));
        run_cmd(c, pw.as_deref(), None)
    })
    .await
    .map_err(err)?;
    let out = match run {
        Ok(o) if o.status.success() => Ok(o),
        Ok(o) => {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stderr),
                String::from_utf8_lossy(&o.stdout)
            );
            Err(format!("Backup failed.\n{}", error_lines(text.trim(), 6)))
        }
        Err(e) => Err(format!("Could not run rsync: {e}")),
    };
    let ok = out.is_ok();
    log_activity(
        &store,
        id,
        format!("backup {label} · {}", if ok { "ok" } else { "failed" }),
    );
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            // Do not leave a half-finished copy that looks like a good backup.
            let _ = fs::remove_dir_all(&dest);
            return Err(e);
        }
    };
    let stats = String::from_utf8_lossy(&out.stdout);
    let facts: Vec<String> = stats
        .lines()
        .filter(|l| l.starts_with("Number of files:") || l.starts_with("Total file size:"))
        .map(|l| format!("  {}", l.trim()))
        .collect();
    Ok(format!(
        "✔ Saved {target}:{remote} to {}\n{}",
        dest.display(),
        facts.join("\n")
    )
    .trim_end()
    .to_string())
}

/// The backups saved for a service, newest first.
#[tauri::command]
pub(crate) fn backup_list(
    store: State<'_, Store>,
    id: i64,
    service: String,
    folder: String,
) -> Result<Vec<String>> {
    let db = store.db()?;
    let server: String = db
        .query_row("SELECT name FROM servers WHERE id=?", [id], |r| r.get(0))
        .map_err(err)?;
    let dir = backup_dir(&folder, &server, &svc_label(&db, id, &service))?;
    let mut names: Vec<String> = match fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| valid_stamp(n))
            .collect(),
        Err(_) => vec![],
    };
    names.sort_by(|a, b| b.cmp(a));
    Ok(names)
}

/// Puts a saved backup back on the server (the way back after a bad deploy) and restarts the service.
/// Files are only overwritten, never deleted; the server's `.env` and node_modules are left alone.
#[tauri::command]
pub(crate) async fn restore_service(
    store: State<'_, Store>,
    id: i64,
    service: String,
    name: String,
) -> Result<String> {
    let kind = kind_of(&store.db()?, id, &service).unwrap_or_default();
    if !["backend", "dotnet", "xray", "ui"].contains(&kind.as_str()) {
        return Err("Restore is available for API, UI and Xray services only.".into());
    }
    if !valid_stamp(&name) {
        return Err("Pick a backup to restore.".into());
    }
    let (target, ssh_pw, cfg, label, server) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let cfg = load_cfg(&db, id, &service)?;
        let server: String = db
            .query_row("SELECT name FROM servers WHERE id=?", [id], |r| r.get(0))
            .map_err(err)?;
        (t, p, cfg, svc_label(&db, id, &service), server)
    };
    let remote = cfg.remote.trim().trim_end_matches('/').to_string();
    let pm2 = if kind == "ui" {
        String::new()
    } else {
        cfg.pm2.trim().to_string()
    };
    let command = if kind == "ui" {
        restart_command("", &cfg.restart)
    } else {
        process_command(&cfg, "restart", false)?
    };
    let net = kind == "dotnet";
    if !safe_path(&remote, true) {
        return Err(
            "Deploy settings are invalid: check the remote folder and the pm2 process name.".into(),
        );
    }
    let src = backup_dir(&cfg.backup, &server, &label)?.join(&name);
    if !src.is_dir() {
        return Err(format!(
            "Backup {name} was not found in {}.",
            cfg.backup.trim()
        ));
    }
    let result: Result<()> = async {
        let (t, pw, s, r) = (target.clone(), ssh_pw.clone(), src.clone(), remote.clone());
        let up = tauri::async_runtime::spawn_blocking(move || {
            let mut c = Command::new("rsync");
            if net {
                c.args(DOTNET_SKIPS);
            }
            c.args(["-rltpz", "--exclude=node_modules", "--exclude=.env", "-e"])
                .arg(rsync_ssh(pw.is_some(), &t))
                .arg(format!("{}/", s.display()))
                .arg(format!("{t}:{r}/"));
            run_cmd(c, pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(|e| format!("Could not run rsync: {e}"))?;
        if !up.status.success() {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&up.stderr),
                String::from_utf8_lossy(&up.stdout)
            );
            return Err(format!("Restore failed.\n{}", error_lines(text.trim(), 6)));
        }
        let restart = if kind == "ui" {
            cfg.restart.clone()
        } else {
            String::new()
        };
        if pm2.is_empty() && restart.trim().is_empty() {
            return Ok(());
        }
        let (t, pw) = (target.clone(), ssh_pw.clone());
        let rs = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&t, &command, pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        if !rs.status.success() {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&rs.stderr),
                String::from_utf8_lossy(&rs.stdout)
            );
            return Err(format!(
                "Files were restored but the restart failed.\n{}",
                error_lines(text.trim(), 6)
            ));
        }
        Ok(())
    }
    .await;
    log_activity(
        &store,
        id,
        format!(
            "restore {label} {name} · {}",
            if result.is_ok() { "ok" } else { "failed" }
        ),
    );
    result?;
    let restarted = kind != "ui" || !cfg.restart.trim().is_empty();
    Ok(format!(
        "✔ Restored backup {name} to {target}:{remote}{}",
        if restarted {
            "\n  Service restarted"
        } else {
            ""
        }
    ))
}
