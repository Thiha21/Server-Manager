use crate::backup::{backup_dir, fmt_bytes, slug, stamp};
use crate::database::mongo::{check_cfg, js, mongo_password, mongo_tool};
use crate::process::{error_lines, quote, run_from_file, run_to_file};
use crate::ssh::{ssh_field, ssh_login, ssh_mux_opts, ssh_run};
use crate::storage::{log_activity, Store};
use crate::{err, Result};
use rusqlite::Connection;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tauri::State;

/// Folder for MongoDB backups: its own setting, else the folder already used
/// for this server's deployment backups.
fn mongo_backup_folder(db: &Connection, id: i64) -> String {
    let get = |k: String| -> String {
        db.query_row("SELECT value FROM settings WHERE key=?", [k], |r| {
            r.get::<_, String>(0)
        })
        .unwrap_or_default()
    };
    let own = get(format!("mongo.backup.{id}"));
    if !own.trim().is_empty() {
        return own;
    }
    let mut st = match db.prepare("SELECT value FROM settings WHERE key LIKE ? ORDER BY key") {
        Ok(s) => s,
        Err(_) => return String::new(),
    };
    let rows = st
        .query_map([format!("deploy.{id}.%")], |r| r.get::<_, String>(0))
        .map(|r| r.filter_map(|x| x.ok()).collect::<Vec<_>>())
        .unwrap_or_default();
    rows.iter()
        .filter_map(|v| serde_json::from_str::<serde_json::Value>(v).ok())
        .filter_map(|v| {
            v.get("backup")
                .and_then(|b| b.as_str())
                .map(|b| b.trim().to_string())
        })
        .find(|b| !b.is_empty())
        .unwrap_or_default()
}

#[tauri::command]
pub(crate) fn mongo_backup_dir(store: State<Store>, id: i64) -> Result<String> {
    Ok(mongo_backup_folder(&store.db()?, id))
}

/// Saves a MongoDB dump (mongodump, gzip archive) of one database, or all of
/// them, into <backup folder>/<server>-mongo/ on this computer.
#[tauri::command]
pub(crate) async fn mongo_backup(
    store: State<'_, Store>,
    id: i64,
    database: Option<String>,
    user: String,
    authdb: String,
    password: Option<String>,
) -> Result<String> {
    let database = database
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());
    if let Some(d) = &database {
        if !ssh_field(d) || d.len() > 64 {
            return Err("The database name may only use letters, digits . _ -".into());
        }
    }
    let (target, ssh_pw, remote, config, dir, server) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let server: String = db
            .query_row("SELECT name FROM servers WHERE id=?", [id], |r| r.get(0))
            .map_err(err)?;
        let dir = backup_dir(&mongo_backup_folder(&db, id), &server, "mongo")?;
        let pw = mongo_password(&db, id, password)?;
        let mut args = String::from("--archive --gzip --quiet");
        let mut config = None;
        if !user.trim().is_empty() {
            let u = user.trim();
            let a = if authdb.trim().is_empty() {
                "admin"
            } else {
                authdb.trim()
            };
            if !ssh_field(a) || u.chars().any(|c| c.is_control()) {
                return Err(
                    "The MongoDB user or auth database has characters that are not allowed.".into(),
                );
            }
            let pw = pw.ok_or("Enter the MongoDB password.")?;
            args += &format!(
                " --username {} --authenticationDatabase {a} --config /dev/stdin",
                quote(u)
            );
            // The password travels on stdin as a config file, never on a command line.
            config = Some(format!("password: {}\n", js(&pw)));
        }
        if let Some(d) = &database {
            args += &format!(" --db {d}");
        }
        let remote = format!(
            "timeout 3600 {}",
            mongo_tool(
                &check_cfg(&db, id, "mongo"),
                config.is_some(),
                "mongodump",
                &args
            )?
        );
        (t, p, remote, config, dir, server)
    };
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let name = format!(
        "{}-{}.archive.gz",
        stamp(),
        database.as_deref().map_or("all".to_string(), slug)
    );
    let file_path = dir.join(&name);
    let (path2, t2) = (file_path.clone(), target.clone());
    let res = tauri::async_runtime::spawn_blocking(move || {
        let mut o = fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let f = o.open(&path2)?;
        let mut c = Command::new("ssh");
        c.args(ssh_mux_opts(ssh_pw.is_some(), &t2))
            .args(["--", t2.dest.as_str(), remote.as_str()]);
        run_to_file(c, ssh_pw.as_deref(), config, f)
    })
    .await
    .map_err(err)?;
    let label = database.clone().unwrap_or_else(|| "all databases".into());
    let outcome: Result<String> = match res {
        Err(e) => Err(format!("Could not run the backup: {e}")),
        Ok((st, stderr)) => {
            let size = fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0);
            let gz = fs::read(&file_path)
                .map(|b| b.starts_with(&[0x1f, 0x8b]))
                .unwrap_or(false);
            if st.success() && size > 20 && gz {
                Ok(format!(
                    "✔ Backed up {label} to {}\n  {}",
                    file_path.display(),
                    fmt_bytes(size)
                ))
            } else {
                let hint = if stderr.contains("requires authentication")
                    || stderr.contains("Authentication failed")
                {
                    "MongoDB rejected the user or password. Check them and try again.".to_string()
                } else if stderr.contains("not found") || stderr.contains("No such file") {
                    "mongodump was not found. Run it inside the container (MongoDB connection → Docker) or install the MongoDB database tools on the server.".to_string()
                } else {
                    error_lines(&stderr, 5)
                };
                Err(format!("Backup failed. {hint}").trim().to_string())
            }
        }
    };
    if outcome.is_err() {
        let _ = fs::remove_file(&file_path);
    }
    log_activity(
        &store,
        id,
        format!(
            "mongo backup {server} · {label} · {}",
            if outcome.is_ok() { "ok" } else { "failed" }
        ),
    );
    outcome
}

pub(crate) fn valid_dump_name(n: &str) -> bool {
    n.ends_with(".archive.gz")
        && n.len() <= 120
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !n.starts_with('.')
}

fn mongo_dump_dir(db: &Connection, id: i64) -> Result<PathBuf> {
    let server: String = db
        .query_row("SELECT name FROM servers WHERE id=?", [id], |r| r.get(0))
        .map_err(err)?;
    backup_dir(&mongo_backup_folder(db, id), &server, "mongo")
}

/// The MongoDB backups saved on this computer for a server, newest first.
#[tauri::command]
pub(crate) fn mongo_backup_list(store: State<Store>, id: i64) -> Result<Vec<String>> {
    let dir = mongo_dump_dir(&store.db()?, id)?;
    let mut names: Vec<String> = match fs::read_dir(&dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| valid_dump_name(n))
            .collect(),
        Err(_) => vec![],
    };
    names.sort_by(|a, b| b.cmp(a));
    Ok(names)
}

/// Puts a saved dump back into MongoDB on the server. With `drop`, each
/// collection in the dump is replaced by the saved copy; without it, documents
/// that already exist are skipped. The `admin` database is left alone when
/// restoring an all-databases dump.
#[tauri::command]
pub(crate) async fn mongo_restore(
    store: State<'_, Store>,
    id: i64,
    name: String,
    drop: bool,
    user: String,
    authdb: String,
    password: Option<String>,
) -> Result<String> {
    if !valid_dump_name(&name) {
        return Err("Pick a backup to restore.".into());
    }
    let (target, ssh_pw, cfg, file_path, args, config, cfg_path) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let file_path = mongo_dump_dir(&db, id)?.join(&name);
        if !file_path.is_file() {
            return Err("That backup file was not found on this computer.".into());
        }
        let pw = mongo_password(&db, id, password)?;
        let mut args = String::from("--archive --gzip");
        if drop {
            args += " --drop";
        }
        if name.ends_with("-all.archive.gz") {
            args += " --nsExclude 'admin.*'";
        }
        let cfg_path = format!(
            "/tmp/.mongo-{}.yml",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let mut config = None;
        if !user.trim().is_empty() {
            let u = user.trim();
            let a = if authdb.trim().is_empty() {
                "admin"
            } else {
                authdb.trim()
            };
            if !ssh_field(a) || u.chars().any(|c| c.is_control()) {
                return Err(
                    "The MongoDB user or auth database has characters that are not allowed.".into(),
                );
            }
            let pw = pw.ok_or("Enter the MongoDB password.")?;
            args += &format!(
                " --username {} --authenticationDatabase {a} --config {cfg_path}",
                quote(u)
            );
            config = Some(format!("password: {}\n", js(&pw)));
        }
        (
            t,
            p,
            check_cfg(&db, id, "mongo"),
            file_path,
            args,
            config,
            cfg_path,
        )
    };
    let result: Result<String> = async {
        if let Some(text) = config {
            // The password reaches the server as a private (0600) file written from stdin,
            // because stdin is busy with the backup itself during the restore.
            let (t, pw, c) = (target.clone(), ssh_pw.clone(), mongo_tool(&cfg, true, "sh", &format!("-c 'umask 077; cat > {cfg_path}'"))?);
            let w = tauri::async_runtime::spawn_blocking(move || ssh_run(&t, &c, pw.as_deref(), Some(text)))
                .await
                .map_err(err)?
                .map_err(err)?;
            if !w.status.success() {
                return Err(format!("Could not prepare the restore. {}", error_lines(&String::from_utf8_lossy(&w.stderr), 3)));
            }
        }
        let remote = format!("timeout 3600 {}", mongo_tool(&cfg, true, "mongorestore", &args)?);
        let (t, pw, fp) = (target.clone(), ssh_pw.clone(), file_path.clone());
        let out = tauri::async_runtime::spawn_blocking(move || {
            let f = fs::File::open(&fp)?;
            let mut c = Command::new("ssh");
            c.args(ssh_mux_opts(pw.is_some(), &t)).args(["--", t.dest.as_str(), remote.as_str()]);
            run_from_file(c, pw.as_deref(), f)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        let stderr = String::from_utf8_lossy(&out.stderr).to_string();
        if out.status.success() {
            let summary: Vec<&str> = stderr.lines().filter(|l| l.contains("document(s)")).collect();
            let tail_line = summary.iter().map(|l| l.split('\t').last().unwrap_or(l).trim()).collect::<Vec<_>>().join("\n  ");
            Ok(format!(
                "✔ Restored {name}{}\n  {}",
                if drop { " (replaced the existing collections)" } else { "" },
                if tail_line.is_empty() { "Done.".to_string() } else { tail_line }
            ))
        } else {
            let hint = if stderr.contains("Authentication failed") || stderr.contains("requires authentication") || stderr.contains("not authorized") {
                "MongoDB rejected the user or password, or the user may not restore. Check them and try again.".to_string()
            } else if stderr.contains("not found") || stderr.contains("No such file") {
                "mongorestore was not found. Use the Docker container setting or install the MongoDB database tools on the server.".to_string()
            } else {
                error_lines(&stderr, 5)
            };
            Err(format!("Restore failed. {hint}").trim().to_string())
        }
    }
    .await;
    // Always remove the temporary password file from the server.
    if let Ok(rm) = mongo_tool(&cfg, false, "rm", &format!("-f {cfg_path}")) {
        let (t, pw) = (target.clone(), ssh_pw.clone());
        let _ = tauri::async_runtime::spawn_blocking(move || ssh_run(&t, &rm, pw.as_deref(), None))
            .await;
    }
    log_activity(
        &store,
        id,
        format!(
            "mongo restore {name} · {}",
            if result.is_ok() { "ok" } else { "failed" }
        ),
    );
    result
}
