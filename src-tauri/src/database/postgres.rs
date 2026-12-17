use crate::backup::{backup_dir, stamp, valid_stamp};
use crate::process::{run_cmd, run_from_file, run_to_file};
use crate::servers::kind_of;
use crate::ssh::{ssh_login, ssh_mux_opts};
use crate::storage::{log_activity, Store};
use crate::{err, Result};
use serde::Deserialize;
use std::fs;
use std::process::Command;
use tauri::State;

use std::io::Read;

#[derive(Deserialize)]
pub(crate) struct Pg {
    host: String,
    port: u16,
    user: String,
    database: String,
    container: String,
    backup: String,
}
fn token(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.len() <= 255
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
impl Pg {
    fn command(&self, action: &str, new_db: &str) -> Result<String> {
        if self.port == 0
            || !token(&self.user)
            || !token(&self.database)
            || self.database.len() > 63
            || matches!(self.database.as_str(), "." | "..")
            || (!self.host.is_empty() && !token(&self.host))
            || (!self.container.is_empty() && !token(&self.container))
        {
            return Err("Check the database, user, port, host and container. Use letters, numbers, dots, underscores or hyphens.".into());
        }
        let prefix = if self.container.is_empty() {
            String::new()
        } else {
            format!("docker exec -i {} ", self.container)
        };
        let mut opts = format!("-w -U {} -p {}", self.user, self.port);
        if !self.host.is_empty() {
            opts += &format!(" -h {}", self.host)
        }
        let db = &self.database;
        match action{
            "check"=>Ok(format!("{prefix}psql {opts} -X -v ON_ERROR_STOP=1 -d {db} -c 'SELECT version(), current_user, current_database();' -c 'SELECT datname AS database, pg_size_pretty(pg_database_size(datname)) AS size FROM pg_database WHERE NOT datistemplate ORDER BY datname;'")),
            "backup"=>Ok(format!("{prefix}pg_dump {opts} -Fc -d {db}")),
            "restore" if token(new_db)&&new_db.len()<=63&&new_db!=db=>Ok(format!("{prefix}createdb {opts} --maintenance-db={db} -T template0 {new_db} </dev/null && {prefix}pg_restore {opts} --single-transaction --no-owner --no-privileges -d {new_db}")),
            _=>Err("Enter a different, unused database name (up to 63 characters).".into())
        }
    }
}
fn archive(f: &mut fs::File) -> Result<()> {
    use std::io::Seek;
    let mut header = [0; 5];
    f.rewind().map_err(err)?;
    if f.read_exact(&mut header).is_err() || &header != b"PGDMP" {
        return Err("Expected a PostgreSQL custom-format backup.".into());
    }
    f.rewind().map_err(err)
}
#[tauri::command]
pub(crate) async fn postgres_action(
    store: State<'_, Store>,
    id: i64,
    service: String,
    cfg: Pg,
    action: String,
    new_db: String,
    name: String,
) -> Result<String> {
    let (t, pw) = {
        let db = store.db()?;
        if kind_of(&db, id, &service).as_deref() != Some("postgres") {
            return Err("Select a PostgreSQL service.".into());
        }
        ssh_login(&db, id)?
    };
    let label = format!("PostgreSQL · {service} · {action}");
    let cmd = cfg.command(&action, &new_db)?;
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut ssh = Command::new("ssh");
        ssh.args(ssh_mux_opts(pw.is_some(), &t))
            .args(["--", &t.dest, &cmd]);
        let pw = pw.as_deref();
        if action == "check" {
            let out = run_cmd(ssh, pw, None).map_err(err)?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let dir = backup_dir(&cfg.backup, &format!("postgres-{id}"), &service)?.join(&cfg.database);
        if action == "backup" {
            fs::create_dir_all(&dir).map_err(err)?;
            let file = dir.join(format!("{}.dump", stamp()));
            let mut tmp = tempfile::NamedTempFile::new_in(&dir).map_err(err)?;
            let (status, msg) =
                run_to_file(ssh, pw, None, tmp.reopen().map_err(err)?).map_err(err)?;
            if !status.success() {
                return Err(format!("pg_dump failed. {msg}"));
            }
            archive(tmp.as_file_mut())?;
            tmp.persist_noclobber(&file).map_err(err)?;
            return Ok(format!("Backup saved to {}", file.display()));
        }
        if !name.strip_suffix(".dump").is_some_and(valid_stamp) {
            return Err("Select a backup.".into());
        }
        let mut f = fs::File::open(dir.join(name)).map_err(err)?;
        archive(&mut f)?;
        let out = run_from_file(ssh, pw, f).map_err(err)?;
        if !out.status.success() {
            return Err(format!(
                "Restore failed. If a new database was created it may be empty. {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(format!(
            "Restored to {new_db}. Original database unchanged."
        ))
    })
    .await
    .map_err(err)?;
    log_activity(
        &store,
        id,
        format!("{label} · {}", if result.is_ok() { "ok" } else { "failed" }),
    );
    result
}
#[tauri::command]
pub(crate) fn postgres_backups(id: i64, service: String, cfg: Pg) -> Result<Vec<String>> {
    cfg.command("backup", "")?;
    let dir = backup_dir(&cfg.backup, &format!("postgres-{id}"), &service)?.join(&cfg.database);
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut files: Vec<_> = fs::read_dir(dir)
        .map_err(err)?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|f| f.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.strip_suffix(".dump").is_some_and(valid_stamp))
        .collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(files)
}
#[test]
fn postgres_commands() {
    let mut cfg = Pg {
        user: "postgres".into(),
        database: "app".into(),
        container: "db".into(),
        port: 5432,
        host: String::new(),
        backup: String::new(),
    };
    assert!(cfg
        .command("backup", "")
        .unwrap()
        .starts_with("docker exec -i db pg_dump"));
    assert!(cfg.command("restore", "app").is_err());
    assert!(cfg.command("restore", "bad;").is_err());
    let restore = cfg.command("restore", "copy").unwrap();
    assert!(restore.contains("</dev/null && docker exec -i db pg_restore"));
    assert!(!restore.contains("--clean"));
    cfg.container.clear();
    assert!(cfg.command("check", "").unwrap().starts_with("psql "));
    cfg.database = "--help".into();
    assert!(cfg.command("check", "").is_err());
}
#[test]
#[ignore = "requires an isolated PostgreSQL test container"]
fn postgres_roundtrip() {
    let cfg = Pg {
        container: std::env::var("SERVER_MANAGER_PG_TEST_CONTAINER").unwrap(),
        port: 5432,
        host: String::new(),
        database: "postgres".into(),
        user: "postgres".into(),
        backup: String::new(),
    };
    assert!(cfg.container.starts_with("server-manager-test-"));
    let shell = |cmd: String| {
        let mut c = Command::new("sh");
        c.args(["-c", &cmd]);
        c
    };
    let query = |db: &str, sql: &str| {
        let o = shell(format!(
            "docker exec {} psql -U postgres -At -d {db} -c {}",
            cfg.container,
            crate::process::quote(sql)
        ))
        .output()
        .unwrap();
        assert!(o.status.success());
        String::from_utf8(o.stdout).unwrap()
    };
    query("postgres", "CREATE TABLE probe AS SELECT 42 AS num");
    assert!(shell(cfg.command("check", "").unwrap())
        .output()
        .unwrap()
        .status
        .success());
    let mut file = tempfile::tempfile().unwrap();
    let (status, msg) = run_to_file(
        shell(cfg.command("backup", "").unwrap()),
        None,
        None,
        file.try_clone().unwrap(),
    )
    .unwrap();
    assert!(status.success(), "{msg}");
    for expected in [true, false] {
        archive(&mut file).unwrap();
        let o = run_from_file(
            shell(cfg.command("restore", "restored").unwrap()),
            None,
            file.try_clone().unwrap(),
        )
        .unwrap();
        assert_eq!(
            o.status.success(),
            expected,
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(query("restored", "SELECT num FROM probe").trim(), "42");
    }
}
