#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod backend;
mod postgres;
use backend::*;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    io::Write,
    process::{Command, Output, Stdio},
};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex,
    },
};
use tauri::{Emitter, Manager, State};

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
struct Store(PathBuf);
impl Store {
    fn db(&self) -> Result<Connection> {
        Connection::open(&self.0).map_err(err)
    }
}
#[derive(Serialize, Deserialize)]
struct Server {
    id: Option<i64>,
    name: String,
    region: String,
    host: String,
    login: String,
    services: Vec<String>,
    #[serde(default, rename = "hasPassword")]
    has_password: bool,
    /// Optional private key (.pem) used for this server, passed to ssh with -i.
    #[serde(default, rename = "keyFile")]
    key_file: Option<String>,
    /// Extra named services (more apps on the same server).
    #[serde(default)]
    custom: Vec<Custom>,
    /// Connect to this server directly even when the proxy switch is on.
    #[serde(default, rename = "skipProxy")]
    skip_proxy: bool,
}
const BUILTIN: [&str; 7] = ["mongo", "postgres", "redis", "backend", "dotnet", "xray", "ui"];
/// A user-defined service. `kind` is backend (deploy + .env), ui (static
/// site deploy) or other (health check only).
#[derive(Serialize, Deserialize, Clone)]
struct Custom {
    #[serde(default)]
    key: String,
    name: String,
    kind: String,
}
fn load_custom(db: &Connection, id: i64) -> Vec<Custom> {
    db.query_row(
        "SELECT value FROM settings WHERE key=?",
        [format!("custom.{id}")],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| serde_json::from_str(&v).ok())
    .unwrap_or_default()
}
/// What a service key is (mongo, backend, ui, xray or other), or None if unknown.
fn kind_of(db: &Connection, id: i64, service: &str) -> Option<String> {
    if BUILTIN.contains(&service) {
        return Some(service.to_string());
    }
    load_custom(db, id)
        .into_iter()
        .find(|c| c.key == service)
        .map(|c| c.kind)
}
fn validate_custom(list: &[Custom]) -> Result<()> {
    if list.len() > 20 {
        return Err("Up to 20 custom services per server.".into());
    }
    let mut seen = std::collections::HashSet::new();
    for c in list {
        let n = c.name.trim();
        if n.is_empty() || n.chars().count() > 40 || n.chars().any(|ch| ch.is_control()) {
            return Err("Give every custom service a name (up to 40 characters).".into());
        }
        if c.kind != "other" && !BUILTIN.contains(&c.kind.as_str()) {
            return Err("Unknown service type.".into());
        }
        if !seen.insert(n.to_lowercase()) {
            return Err(format!("Two custom services are both named {n}."));
        }
    }
    Ok(())
}
/// Keeps the keys of services that already exist, gives new ones a fresh key,
/// and forgets the settings of removed ones.
fn store_custom(db: &Connection, id: i64, new: Vec<Custom>) -> Result<()> {
    let old = load_custom(db, id);
    let mut next = old
        .iter()
        .filter_map(|c| c.key.strip_prefix('c')?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let mut used = std::collections::HashSet::new();
    let mut out = vec![];
    for c in new {
        let key = if old.iter().any(|o| o.key == c.key) && used.insert(c.key.clone()) {
            c.key
        } else {
            next += 1;
            format!("c{next}")
        };
        out.push(Custom { key, name: c.name.trim().to_string(), kind: c.kind });
    }
    for o in &old {
        if !out.iter().any(|c| c.key == o.key) {
            for k in ["deploy", "check", "source", "postgres"] {
                db.execute(
                    "DELETE FROM settings WHERE key=?",
                    [format!("{k}.{id}.{}", o.key)],
                )
                .map_err(err)?;
            }
        }
    }
    if out.is_empty() {
        db.execute("DELETE FROM settings WHERE key=?", [format!("custom.{id}")])
            .map_err(err)?;
    } else {
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,?)",
            params![format!("custom.{id}"), serde_json::to_string(&out).map_err(err)?],
        )
        .map_err(err)?;
    }
    Ok(())
}
/// Where to connect, and which key file (if any) to offer.
#[derive(Clone)]
struct Target {
    dest: String,
    key: Option<String>,
    /// SOCKS5 proxy `host:port` to tunnel through, when switched on.
    proxy: Option<String>,
}
/// True when this server is set to connect directly, whatever the proxy switch says.
fn skips_proxy(db: &Connection, id: i64) -> bool {
    db.query_row(
        "SELECT 1 FROM settings WHERE key=?",
        [format!("noproxy.{id}")],
        |_| Ok(()),
    )
    .is_ok()
}
const DEFAULT_PROXY: &str = "127.0.0.1:2080";
/// Global proxy settings (one for every server): `(address, on)`.
fn load_proxy(db: &Connection) -> (String, bool) {
    // The proxy is a Mac feature (it needs `nc`); on Windows the VPN's own
    // app allow-list does this job, so the setting is always off there.
    if cfg!(windows) {
        return (DEFAULT_PROXY.to_string(), false);
    }
    db.query_row("SELECT value FROM settings WHERE key='proxy.global'", [], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
    .map(|v| {
        (
            v["addr"].as_str().unwrap_or(DEFAULT_PROXY).to_string(),
            v["on"].as_bool().unwrap_or(false),
        )
    })
    .unwrap_or((DEFAULT_PROXY.to_string(), false))
}
fn store_proxy(db: &Connection, addr: &str, on: bool) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO settings VALUES('proxy.global',?)",
        [serde_json::json!({"addr": addr, "on": on}).to_string()],
    )
    .map_err(err)?;
    Ok(())
}
/// Accepts `host:port` (an optional `socks5://` prefix is dropped) and returns it cleaned.
fn clean_proxy(input: &str) -> Result<String> {
    let t = input.trim();
    let t = t.strip_prefix("socks5://").unwrap_or(t);
    let bad = || "Proxy must look like 127.0.0.1:2080 (host and port).".to_string();
    let (host, port) = t.rsplit_once(':').ok_or_else(bad)?;
    let port_ok = port.parse::<u16>().map_or(false, |p| p > 0);
    let host_ok = !host.is_empty()
        && !host.starts_with('-')
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !port_ok || !host_ok {
        return Err(bad());
    }
    Ok(format!("{host}:{port}"))
}
#[derive(Serialize)]
struct ProxyCfg {
    addr: String,
    on: bool,
}
#[tauri::command]
fn proxy_get(store: State<Store>) -> Result<ProxyCfg> {
    let (addr, on) = load_proxy(&store.db()?);
    Ok(ProxyCfg { addr, on })
}
#[tauri::command]
fn proxy_set(store: State<Store>, addr: String, on: bool) -> Result<ProxyCfg> {
    let addr = clean_proxy(&addr)?;
    store_proxy(&store.db()?, &addr, on)?;
    Ok(ProxyCfg { addr, on })
}
impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.dest)
    }
}
/// A key path we are willing to hand to ssh (and to rsync's -e string).
fn check_key(path: &str) -> Result<()> {
    if path.chars().any(|c| c.is_control() || c == '\'' || c == '"') {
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
const KEYCHAIN_SERVICE: &str = "local.servermanager.desktop";
// Imported profiles can keep using existing Keychain entries without exporting secrets.
static IMPORTED_ACCOUNTS: std::sync::OnceLock<HashMap<String,String>> = std::sync::OnceLock::new();
fn credential(account: &str) -> keyring::Result<keyring::Entry> {
    let service = IMPORTED_ACCOUNTS.get().and_then(|m| m.get(account))
        .map(String::as_str).unwrap_or(KEYCHAIN_SERVICE);
    keyring::Entry::new(service, account)
}
fn entry(id: i64) -> Result<keyring::Entry> {
    credential(&format!("server-{id}")).map_err(err)
}
fn forget_password(db: &Connection, id: i64) -> Result<()> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    db.execute("DELETE FROM settings WHERE key=?", [format!("pw.{id}")])
        .map_err(err)?;
    Ok(())
}
fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("BEGIN; CREATE TABLE IF NOT EXISTS servers(id INTEGER PRIMARY KEY,name TEXT NOT NULL COLLATE NOCASE UNIQUE,region TEXT NOT NULL,host TEXT NOT NULL,login TEXT NOT NULL,services TEXT NOT NULL);CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);CREATE TABLE IF NOT EXISTS activity(id INTEGER PRIMARY KEY,server INTEGER,message TEXT NOT NULL,ts INTEGER NOT NULL DEFAULT(unixepoch())); COMMIT;").map_err(err)
}
#[tauri::command]
fn servers(store: State<Store>) -> Result<Vec<Server>> {
    let db = store.db()?;
    let mut q = db
        .prepare("SELECT id,name,region,host,login,services FROM servers ORDER BY id")
        .map_err(err)?;
    let rows = q
        .query_map([], |r| {
            Ok(Server {
                id: r.get(0)?,
                name: r.get(1)?,
                region: r.get(2)?,
                host: r.get(3)?,
                login: r.get(4)?,
                services: r
                    .get::<_, String>(5)?
                    .split(',')
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect(),
                has_password: false,
                key_file: None,
                custom: vec![],
                skip_proxy: false,
            })
        })
        .map_err(err)?;
    let mut list: Vec<Server> = rows.collect::<rusqlite::Result<_>>().map_err(err)?;
    for s in &mut list {
        s.has_password = db
            .query_row(
                "SELECT 1 FROM settings WHERE key=?",
                [format!("pw.{}", s.id.unwrap_or(0))],
                |_| Ok(()),
            )
            .is_ok();
        s.key_file = db
            .query_row(
                "SELECT value FROM settings WHERE key=?",
                [format!("key.{}", s.id.unwrap_or(0))],
                |r| r.get(0),
            )
            .ok();
        s.custom = load_custom(&db, s.id.unwrap_or(0));
        s.skip_proxy = skips_proxy(&db, s.id.unwrap_or(0));
    }
    Ok(list)
}
fn ssh_field(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
#[tauri::command]
fn save_server(store: State<Store>, server: Server, password: Option<String>) -> Result<i64> {
    if server.name.trim().is_empty()
        || !ssh_field(&server.host)
        || !ssh_field(&server.login)
        || (server.services.is_empty() && server.custom.is_empty())
        || !server
            .services
            .iter()
            .all(|s| BUILTIN.contains(&s.as_str()))
    {
        return Err("Enter a name, valid SSH host and user, and at least one service.".into());
    }
    validate_custom(&server.custom)?;
    for kind in ["mongo", "redis"] {
        if server.services.iter().filter(|s| *s == kind).count()
            + server.custom.iter().filter(|c| c.kind == kind).count() > 1 {
            return Err(format!("Only one {kind} connection is supported per server."));
        }
    }
    let key_file = server
        .key_file
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty());
    if let Some(k) = key_file {
        check_key(k)?;
    }
    let db = store.db()?;
    let args = params![
        server.name.trim(),
        server.region.trim(),
        server.host,
        server.login,
        server.services.join(",")
    ];
    let id = if let Some(id) = server.id {
        db.execute(
            "UPDATE servers SET name=?1,region=?2,host=?3,login=?4,services=?5 WHERE id=?6",
            params![
                server.name.trim(),
                server.region.trim(),
                server.host,
                server.login,
                server.services.join(","),
                id
            ],
        )
        .map_err(err)?;
        id
    } else {
        db.execute(
            "INSERT INTO servers(name,region,host,login,services) VALUES(?,?,?,?,?)",
            args,
        )
        .map_err(err)?;
        db.last_insert_rowid()
    };
    store_custom(&db, id, server.custom)?;
    if server.skip_proxy {
        db.execute("INSERT OR REPLACE INTO settings VALUES(?,'1')", [format!("noproxy.{id}")])
            .map_err(err)?;
    } else {
        db.execute("DELETE FROM settings WHERE key=?", [format!("noproxy.{id}")])
            .map_err(err)?;
    }
    match key_file {
        Some(k) => {
            db.execute(
                "INSERT OR REPLACE INTO settings VALUES(?,?)",
                params![format!("key.{id}"), k],
            )
            .map_err(err)?;
        }
        None => {
            db.execute("DELETE FROM settings WHERE key=?", [format!("key.{id}")])
                .map_err(err)?;
        }
    }
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        entry(id)?.set_password(&pw).map_err(err)?;
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,'1')",
            [format!("pw.{id}")],
        )
        .map_err(err)?;
    }
    Ok(id)
}
#[tauri::command]
fn clear_password(store: State<Store>, id: i64) -> Result<()> {
    forget_password(&store.db()?, id)
}
#[tauri::command]
fn delete_server(store: State<Store>, id: i64) -> Result<()> {
    let db = store.db()?;
    forget_password(&db, id)?;
    forget_mongo(&db, id)?;
    forget_redis(&db, id)?;
    db.execute("DELETE FROM settings WHERE key LIKE ?", [format!("postgres.{id}.%")])
        .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key LIKE ?", [format!("deploy.{id}.%")])
        .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key=?", [format!("key.{id}")])
        .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key=?", [format!("noproxy.{id}")])
        .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key LIKE ?", [format!("check.{id}.%")])
        .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key LIKE ?", [format!("source.{id}.%")])
        .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key=?", [format!("custom.{id}")])
        .map_err(err)?;
    db.execute("DELETE FROM activity WHERE server=?", [id])
        .map_err(err)?;
    db.execute("DELETE FROM servers WHERE id=?", [id])
        .map_err(err)?;
    Ok(())
}
#[tauri::command]
fn setting(store: State<Store>, key: String) -> Result<String> {
    use rusqlite::OptionalExtension;
    Ok(store
        .db()?
        .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()
        .map_err(err)?
        .unwrap_or_default())
}
#[tauri::command]
fn save_setting(store: State<Store>, key: String, value: String) -> Result<()> {
    store
        .db()?
        .execute(
            "INSERT OR REPLACE INTO settings VALUES(?,?)",
            params![key, value],
        )
        .map_err(err)?;
    Ok(())
}
#[tauri::command]
fn history(store: State<Store>, id: i64) -> Result<Vec<(i64, String)>> {
    let db = store.db()?;
    let mut q = db
        .prepare("SELECT ts,message FROM activity WHERE server=? ORDER BY id DESC LIMIT 10")
        .map_err(err)?;
    let rows = q
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}
/// Per-server MongoDB connection settings (key `check.<id>.mongo`; older
/// entries may carry unused health-check fields, which are ignored).
#[derive(Deserialize, Default)]
struct CheckCfg {
    /// MongoDB only: "docker" (default) or "host".
    #[serde(default)]
    mode: String,
    /// MongoDB only: Docker container name.
    #[serde(default)]
    container: String,
}
fn check_cfg(db: &Connection, id: i64, service: &str) -> CheckCfg {
    db.query_row(
        "SELECT value FROM settings WHERE key=?",
        [format!("check.{id}.{service}")],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| serde_json::from_str(&v).ok())
    .unwrap_or_default()
}
/// `<tool> <args>` (mongosh, mongodump…) on the server, inside the configured
/// container unless the service is set to run directly on the host.
fn mongo_tool(cfg: &CheckCfg, interactive: bool, tool: &str, args: &str) -> Result<String> {
    if cfg.mode == "host" {
        return Ok(format!("{tool} {args}"));
    }
    let name = match cfg.container.trim() {
        "" => "mongo",
        n => n,
    };
    if !ssh_field(name) {
        return Err("The MongoDB container name may only use letters, digits . _ -".into());
    }
    Ok(format!("docker exec {}{name} {tool} {args}", if interactive { "-i " } else { "" }))
}
fn mongo_shell(cfg: &CheckCfg, interactive: bool, args: &str) -> Result<String> {
    mongo_tool(cfg, interactive, "mongosh", args)
}
fn ssh_opts(password: bool, target: &Target) -> Vec<String> {
    let mut v: Vec<String> = [
        "-o",
        if password { "BatchMode=no" } else { "BatchMode=yes" },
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
        v.extend(["-i".into(), k.to_string(), "-o".into(), "IdentitiesOnly=yes".into()]);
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
fn mux_dir() -> Option<PathBuf> {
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
fn ssh_mux_opts(password: bool, target: &Target) -> Vec<String> {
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
fn ssh_login(db: &Connection, id: i64) -> Result<(Target, Option<String>)> {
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
/// Points `cmd` at a throwaway SSH_ASKPASS helper; the password itself only
/// travels in the child's environment, never on disk.
fn askpass_file() -> std::io::Result<PathBuf> {
    let path = std::env::temp_dir().join(format!(
        "server-manager-askpass-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    fs::write(&path, "#!/bin/sh\nprintf '%s\\n' \"$SERVER_MANAGER_SSH_PASS\"\n")?;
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
fn run_cmd(mut cmd: Command, pw: Option<&str>, input: Option<String>) -> std::io::Result<Output> {
    let helper = match pw {
        Some(p) => Some(askpass(&mut cmd, p)?),
        None => None,
    };
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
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
fn ssh_run(target: &Target, remote: &str, pw: Option<&str>, input: Option<String>) -> std::io::Result<Output> {
    let mut c = Command::new("ssh");
    c.args(ssh_mux_opts(pw.is_some(), target))
        .args(["--", target.dest.as_str(), remote]);
    run_cmd(c, pw, input)
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
#[tauri::command]
async fn build_mac(folder: String, script: String, release: Option<String>) -> Result<String> {
    if !cfg!(target_os = "macos") {
        return Err("This build needs a Mac.".into());
    }
    let root = fs::canonicalize(folder).map_err(err)?;
    let file = fs::canonicalize(script).map_err(err)?;
    if !root.is_dir()
        || !file.is_file()
        || !file.starts_with(&root)
        || file.extension() != Some(std::ffi::OsStr::new("sh"))
    {
        return Err("Choose a shell packaging script inside the source folder.".into());
    }
    let started = std::time::SystemTime::now() - std::time::Duration::from_secs(2);
    let scan_root = root.clone();
    let output = tauri::async_runtime::spawn_blocking(move || {
        Command::new("/bin/sh").arg(file).current_dir(root).output()
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        match newest_since(&scan_root, ".dmg", started, 2) {
            Some((dmg, _)) => {
                let copied = to_release(&dmg, &release)?;
                Ok(format!("✔ Installer built\n  {}{}", dmg.display(), copied))
            }
            None => Err("The build finished but no new .dmg was found in the source folder. Check the script's output folder.".into()),
        }
    } else {
        Err(format!("The packaging script failed ({}).\n{}", output.status, error_lines(&log, 8)))
    }
}
#[tauri::command]
async fn build_service(folder: String) -> Result<String> {
    let dir = fs::canonicalize(folder).map_err(err)?;
    let manifest = fs::read(dir.join("package.json"))
        .map_err(|_| "Choose a folder containing package.json".to_owned())?;
    let package: serde_json::Value = serde_json::from_slice(&manifest).map_err(err)?;
    if package
        .pointer("/scripts/build")
        .and_then(|v| v.as_str())
        .is_none()
    {
        return Err("This package has no build script.".into());
    }
    let out = tauri::async_runtime::spawn_blocking(move || {
        let npm = if cfg!(target_os = "windows") {
            "npm.cmd"
        } else {
            "npm"
        };
        let mut paths = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        if cfg!(target_os = "macos") {
            paths.extend([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ])
        }
        Command::new(npm)
            .args(["run", "build"])
            .env(
                "PATH",
                std::env::join_paths(paths).map_err(std::io::Error::other)?,
            )
            .current_dir(dir)
            .output()
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(String::new())
    } else {
        Err(format!("Build failed.\n{}", error_lines(&text, 8)))
    }
}
const WRITE_WORDS: [&str; 16] = [
    "insert", "update", "delete", "remove", "drop", "replace", "bulkwrite", "createcollection",
    "createindex", "rename", "save(", "findandmodify", "$out", "$merge", "runcommand", "admincommand",
];
fn looks_like_write(q: &str) -> bool {
    let q = q.to_lowercase();
    WRITE_WORDS.iter().any(|w| q.contains(w))
}
fn mongo_password(db: &Connection, id: i64, typed: Option<String>) -> Result<Option<String>> {
    if let Some(p) = typed.filter(|p| !p.is_empty()) {
        return Ok(Some(p));
    }
    let saved = db
        .query_row(
            "SELECT 1 FROM settings WHERE key=?",
            [format!("mongopw.{id}")],
            |_| Ok(()),
        )
        .is_ok();
    if !saved {
        return Ok(None);
    }
    credential(&format!("mongo-{id}"))
        .and_then(|e| e.get_password())
        .map(Some)
        .map_err(err)
}
fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}
fn mongo_preamble(user: &str, pass: &Option<String>, authdb: &str) -> Result<String> {
    if user.is_empty() {
        return Ok(String::new());
    }
    let pass = pass.as_deref().ok_or("Enter the MongoDB password.")?;
    let authdb = if authdb.trim().is_empty() { "admin" } else { authdb.trim() };
    Ok(format!(
        "db.getSiblingDB({}).auth({}, {});\n",
        js(authdb),
        js(user),
        js(pass)
    ))
}
async fn mongo_run(target: Target, ssh_pw: Option<String>, remote: String, script: String) -> Result<String> {
    let out = tauri::async_runtime::spawn_blocking(move || {
        ssh_run(&target, &remote, ssh_pw.as_deref(), Some(script))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let mut text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.chars().count() > 20000 {
        text = text.chars().take(20000).collect::<String>() + "\n… output truncated";
    }
    let hint = String::from_utf8_lossy(&out.stderr).contains("requires authentication");
    if out.status.success() {
        Ok(text)
    } else if hint {
        Err("MongoDB requires authentication. Enter the MongoDB user and password (and the auth database, usually admin) and try again.".into())
    } else {
        Err(format!(
            "Query failed. {}\n{}",
            String::from_utf8_lossy(&out.stderr).trim(),
            text
        )
        .trim()
        .to_string())
    }
}
#[tauri::command]
fn save_mongo(
    store: State<Store>,
    id: i64,
    user: String,
    authdb: String,
    password: Option<String>,
) -> Result<()> {
    let db = store.db()?;
    for (k, v) in [(format!("mongo.user.{id}"), user), (format!("mongo.authdb.{id}"), authdb)] {
        db.execute("INSERT OR REPLACE INTO settings VALUES(?,?)", params![k, v])
            .map_err(err)?;
    }
    if let Some(pw) = password.filter(|p| !p.is_empty()) {
        credential(&format!("mongo-{id}"))
            .and_then(|e| e.set_password(&pw))
            .map_err(err)?;
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,'1')",
            [format!("mongopw.{id}")],
        )
        .map_err(err)?;
    }
    Ok(())
}
fn forget_mongo(db: &Connection, id: i64) -> Result<()> {
    match credential(&format!("mongo-{id}")).map_err(err)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    for k in ["mongo.user", "mongo.authdb", "mongopw"] {
        db.execute("DELETE FROM settings WHERE key=?", [format!("{k}.{id}")])
            .map_err(err)?;
    }
    Ok(())
}
#[tauri::command]
fn clear_mongo_password(store: State<Store>, id: i64) -> Result<()> {
    let db = store.db()?;
    match credential(&format!("mongo-{id}")).map_err(err)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    db.execute("DELETE FROM settings WHERE key=?", [format!("mongopw.{id}")])
        .map_err(err)?;
    Ok(())
}
/// A parsed `redis://[user]:[password]@host[:port][/db]` connection string.
#[derive(Debug, PartialEq)]
struct RedisConn {
    host: String,
    port: u16,
    user: Option<String>,
    pass: Option<String>,
}
fn pct_decode(s: &str) -> Result<String> {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        if b[i] == b'%' {
            let h = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or("The connection string has a bad % escape.")?;
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "The connection string is not valid text.".to_string())
}
fn parse_redis(url: &str) -> Result<RedisConn> {
    let url = url.trim();
    let rest = if let Some(r) = url.strip_prefix("redis://") {
        r
    } else if url.starts_with("rediss://") {
        return Err("rediss:// (TLS) cannot be checked here. Use redis://.".into());
    } else {
        return Err("The connection string must start with redis://".into());
    };
    let (auth, hostpart) = match rest.rfind('@') {
        Some(i) => (Some(&rest[..i]), &rest[i + 1..]),
        None => (None, rest),
    };
    let hostport = hostpart.split(['/', '?']).next().unwrap_or("");
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (
            h,
            p.parse::<u16>().ok().filter(|p| *p > 0).ok_or("The port must be a number from 1 to 65535.")?,
        ),
        None => (hostport, 6379),
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err("The host may only use letters, digits . _ - (example: redis://127.0.0.1:6379).".into());
    }
    let some = |t: &str| -> Result<Option<String>> {
        if t.is_empty() {
            return Ok(None);
        }
        let d = pct_decode(t)?;
        if d.chars().any(|c| c.is_control()) || d.len() > 200 {
            return Err("The user or password has characters that are not allowed.".into());
        }
        Ok(Some(d))
    };
    let (user, pass) = match auth {
        None => (None, None),
        Some(a) => match a.split_once(':') {
            Some((u, p)) => (some(u)?, some(p)?),
            None => (None, some(a)?),
        },
    };
    Ok(RedisConn { host: host.into(), port, user, pass })
}
/// The string with its password hidden, safe to show and keep in the database.
fn mask_redis(url: &str) -> String {
    let url = url.trim();
    let Some(rest) = url.strip_prefix("redis://") else { return url.into() };
    match rest.rfind('@') {
        Some(i) => {
            let user = rest[..i].split_once(':').map_or("", |(u, _)| u);
            format!("redis://{user}:****@{}", &rest[i + 1..])
        }
        None => url.into(),
    }
}
fn resp(args: &[&str]) -> String {
    let mut s = format!("*{}\r\n", args.len());
    for a in args {
        s += &format!("${}\r\n{a}\r\n", a.len());
    }
    s
}
/// Shell script (run with `bash -s` on the server) that talks to Redis over
/// /dev/tcp, so neither redis-cli nor Docker is needed. The password travels
/// inside the script on stdin, never on a command line.
fn redis_probe_script(c: &RedisConn) -> String {
    let mut payload = String::new();
    match (&c.user, &c.pass) {
        (Some(u), Some(p)) => payload += &resp(&["AUTH", u, p]),
        (None, Some(p)) => payload += &resp(&["AUTH", p]),
        _ => {}
    }
    for cmd in [vec!["PING"], vec!["INFO", "server"], vec!["INFO", "memory"], vec!["INFO", "clients"], vec!["QUIT"]] {
        payload += &resp(&cmd);
    }
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, payload);
    format!(
        "if ! (exec 3<>/dev/tcp/{h}/{p}) 2>/dev/null; then echo SERVER_MANAGER_NO_CONNECT; exit 3; fi\n\
         exec 3<>/dev/tcp/{h}/{p}\n\
         printf %s '{b64}' | base64 -d >&3\n\
         tr -d '\\r' <&3\n",
        h = c.host,
        p = c.port
    )
}
fn uptime_text(secs: u64) -> String {
    match secs {
        s if s >= 86400 => format!("{}d {}h", s / 86400, s % 86400 / 3600),
        s if s >= 3600 => format!("{}h {}m", s / 3600, s % 3600 / 60),
        s => format!("{}m", s / 60),
    }
}
/// What the replies from `redis_probe_script` say about Redis.
fn redis_verdict(text: &str, c: &RedisConn) -> Result<String> {
    let at = format!("{}:{}", c.host, c.port);
    if text.contains("SERVER_MANAGER_NO_CONNECT") {
        return Err(format!("Redis is NOT running: nothing is listening on {at} on the server."));
    }
    let info = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k).and_then(|v| v.strip_prefix(':')))
            .map(|v| v.trim().to_string())
    };
    if text.contains("+PONG") {
        let mut parts = vec![format!("Redis is running at {at}")];
        if let Some(v) = info("redis_version") {
            parts.push(format!("version {v}"));
        }
        if let Some(u) = info("uptime_in_seconds").and_then(|u| u.parse().ok()) {
            parts.push(format!("up {}", uptime_text(u)));
        }
        if let Some(m) = info("used_memory_human") {
            parts.push(format!("memory {m}"));
        }
        if let Some(n) = info("connected_clients") {
            parts.push(format!("{n} clients"));
        }
        return Ok(parts.join(" · "));
    }
    if text.contains("-NOAUTH") || text.contains("Authentication required") {
        return Ok(format!(
            "Redis is running at {at}, but it needs a password. Put it in the connection string: redis://:PASSWORD@{at}"
        ));
    }
    if text.contains("-WRONGPASS") || text.contains("invalid password") || text.contains("-ERR AUTH") {
        return Ok(format!("Redis is running at {at}, but it did not accept the password in the connection string."));
    }
    Err(format!("Redis did not answer correctly at {at}. {}", tail(text.trim(), 3)))
}
fn saved_redis(db: &Connection, id: i64) -> Result<Option<String>> {
    let get = |k: &str| -> Option<String> {
        db.query_row("SELECT value FROM settings WHERE key=?", [format!("{k}.{id}")], |r| r.get(0)).ok()
    };
    if let Some(u) = get("redis.url") {
        return Ok(Some(u));
    }
    if get("redis.pw").is_none() {
        return Ok(None);
    }
    credential(&format!("redis-{id}"))
        .and_then(|e| e.get_password())
        .map(Some)
        .map_err(err)
}
fn forget_redis(db: &Connection, id: i64) -> Result<()> {
    match credential(&format!("redis-{id}")).map_err(err)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    for k in ["redis.url", "redis.shown", "redis.pw"] {
        db.execute("DELETE FROM settings WHERE key=?", [format!("{k}.{id}")]).map_err(err)?;
    }
    Ok(())
}
/// Saves the connection string; a password in it goes to the Keychain, and
/// only a masked copy is kept in the database. Returns the text to show.
#[tauri::command]
fn redis_save(store: State<Store>, id: i64, url: String) -> Result<String> {
    let conn = parse_redis(&url)?;
    let db = store.db()?;
    forget_redis(&db, id)?;
    let shown = mask_redis(&url);
    let put = |k: &str, v: &str| {
        db.execute("INSERT OR REPLACE INTO settings VALUES(?,?)", params![format!("{k}.{id}"), v]).map_err(err)
    };
    put("redis.shown", &shown)?;
    if conn.pass.is_some() {
        credential(&format!("redis-{id}"))
            .and_then(|e| e.set_password(url.trim()))
            .map_err(err)?;
        put("redis.pw", "1")?;
    } else {
        put("redis.url", url.trim())?;
    }
    Ok(shown)
}
#[tauri::command]
fn redis_forget(store: State<Store>, id: i64) -> Result<()> {
    forget_redis(&store.db()?, id)
}
/// Is Redis answering? Runs the probe on the server over SSH; `url` is what
/// is typed in the box (None = the saved one, or 127.0.0.1:6379).
#[tauri::command]
async fn redis_check(store: State<'_, Store>, id: i64, url: Option<String>) -> Result<String> {
    let (target, ssh_pw, conn) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let raw = match url.filter(|u| !u.trim().is_empty()) {
            Some(u) => u,
            None => saved_redis(&db, id)?.unwrap_or_else(|| "redis://127.0.0.1:6379".into()),
        };
        (t, p, parse_redis(&raw)?)
    };
    let script = redis_probe_script(&conn);
    let out = tauri::async_runtime::spawn_blocking(move || {
        ssh_run(&target, "timeout 12 bash -s", ssh_pw.as_deref(), Some(script))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    match out.status.code() {
        Some(255) => Err(format!(
            "Could not reach the server over SSH, so Redis was not checked. {}",
            tail(String::from_utf8_lossy(&out.stderr).trim(), 3)
        )),
        Some(124) => Err(format!(
            "Redis did not answer within 12 seconds at {}:{}.",
            conn.host, conn.port
        )),
        _ => redis_verdict(&text, &conn),
    }
}
/// Runs a command whose output (a database dump) is streamed straight into
/// `out` instead of being held in memory. Returns the exit status and stderr.
fn run_to_file(mut cmd: Command, pw: Option<&str>, input: Option<String>, out: fs::File) -> std::io::Result<(std::process::ExitStatus, String)> {
    let helper = match pw {
        Some(p) => Some(askpass(&mut cmd, p)?),
        None => None,
    };
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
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
/// Folder for MongoDB backups: its own setting, else the folder already used
/// for this server's deployment backups.
fn mongo_backup_folder(db: &Connection, id: i64) -> String {
    let get = |k: String| -> String {
        db.query_row("SELECT value FROM settings WHERE key=?", [k], |r| r.get::<_, String>(0)).unwrap_or_default()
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
        .filter_map(|v| v.get("backup").and_then(|b| b.as_str()).map(|b| b.trim().to_string()))
        .find(|b| !b.is_empty())
        .unwrap_or_default()
}
#[tauri::command]
fn mongo_backup_dir(store: State<Store>, id: i64) -> Result<String> {
    Ok(mongo_backup_folder(&store.db()?, id))
}
/// Saves a MongoDB dump (mongodump, gzip archive) of one database, or all of
/// them, into <backup folder>/<server>-mongo/ on this computer.
#[tauri::command]
async fn mongo_backup(
    store: State<'_, Store>,
    id: i64,
    database: Option<String>,
    user: String,
    authdb: String,
    password: Option<String>,
) -> Result<String> {
    let database = database.map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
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
            let a = if authdb.trim().is_empty() { "admin" } else { authdb.trim() };
            if !ssh_field(a) || u.chars().any(|c| c.is_control()) {
                return Err("The MongoDB user or auth database has characters that are not allowed.".into());
            }
            let pw = pw.ok_or("Enter the MongoDB password.")?;
            args += &format!(" --username {} --authenticationDatabase {a} --config /dev/stdin", quote(u));
            // The password travels on stdin as a config file, never on a command line.
            config = Some(format!("password: {}\n", js(&pw)));
        }
        if let Some(d) = &database {
            args += &format!(" --db {d}");
        }
        let remote = format!("timeout 3600 {}", mongo_tool(&check_cfg(&db, id, "mongo"), config.is_some(), "mongodump", &args)?);
        (t, p, remote, config, dir, server)
    };
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let name = format!("{}-{}.archive.gz", stamp(), database.as_deref().map_or("all".to_string(), slug));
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
        c.args(ssh_mux_opts(ssh_pw.is_some(), &t2)).args(["--", t2.dest.as_str(), remote.as_str()]);
        run_to_file(c, ssh_pw.as_deref(), config, f)
    })
    .await
    .map_err(err)?;
    let label = database.clone().unwrap_or_else(|| "all databases".into());
    let outcome: Result<String> = match res {
        Err(e) => Err(format!("Could not run the backup: {e}")),
        Ok((st, stderr)) => {
            let size = fs::metadata(&file_path).map(|m| m.len()).unwrap_or(0);
            let gz = fs::read(&file_path).map(|b| b.starts_with(&[0x1f, 0x8b])).unwrap_or(false);
            if st.success() && size > 20 && gz {
                Ok(format!("✔ Backed up {label} to {}\n  {}", file_path.display(), fmt_bytes(size)))
            } else {
                let hint = if stderr.contains("requires authentication") || stderr.contains("Authentication failed") {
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
    log_activity(&store, id, format!("mongo backup {server} · {label} · {}", if outcome.is_ok() { "ok" } else { "failed" }));
    outcome
}
fn fmt_bytes(n: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1024.0 && i < u.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", u[i]) }
}
/// Like `run_cmd`, but the command's input is streamed from a file.
fn run_from_file(mut cmd: Command, pw: Option<&str>, input: fs::File) -> std::io::Result<Output> {
    let helper = match pw {
        Some(p) => Some(askpass(&mut cmd, p)?),
        None => None,
    };
    cmd.stdin(Stdio::from(input)).stdout(Stdio::piped()).stderr(Stdio::piped());
    let res = cmd.spawn().and_then(|c| c.wait_with_output());
    if let Some(h) = helper {
        let _ = fs::remove_file(h);
    }
    res
}
fn valid_dump_name(n: &str) -> bool {
    n.ends_with(".archive.gz")
        && n.len() <= 120
        && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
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
fn mongo_backup_list(store: State<Store>, id: i64) -> Result<Vec<String>> {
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
async fn mongo_restore(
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
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
        );
        let mut config = None;
        if !user.trim().is_empty() {
            let u = user.trim();
            let a = if authdb.trim().is_empty() { "admin" } else { authdb.trim() };
            if !ssh_field(a) || u.chars().any(|c| c.is_control()) {
                return Err("The MongoDB user or auth database has characters that are not allowed.".into());
            }
            let pw = pw.ok_or("Enter the MongoDB password.")?;
            args += &format!(" --username {} --authenticationDatabase {a} --config {cfg_path}", quote(u));
            config = Some(format!("password: {}\n", js(&pw)));
        }
        (t, p, check_cfg(&db, id, "mongo"), file_path, args, config, cfg_path)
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
        let _ = tauri::async_runtime::spawn_blocking(move || ssh_run(&t, &rm, pw.as_deref(), None)).await;
    }
    log_activity(&store, id, format!("mongo restore {name} · {}", if result.is_ok() { "ok" } else { "failed" }));
    result
}
#[tauri::command]
async fn mongo_databases(
    store: State<'_, Store>,
    id: i64,
    user: String,
    authdb: String,
    password: Option<String>,
) -> Result<Vec<String>> {
    let (target, ssh_pw, pre, remote) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let pw = mongo_password(&db, id, password)?;
        let remote = format!(
            "timeout 40 {}",
            mongo_shell(&check_cfg(&db, id, "mongo"), true, "--quiet --norc --file /dev/stdin")?
        );
        (t, p, mongo_preamble(user.trim(), &pw, &authdb)?, remote)
    };
    let script = format!(
        "{pre}print(JSON.stringify(db.getSiblingDB('admin').adminCommand({{listDatabases:1,nameOnly:true}}).databases.map(d=>d.name)));\n"
    );
    let text = mongo_run(target, ssh_pw, remote, script).await?;
    let line = text.lines().last().unwrap_or("[]");
    serde_json::from_str(line).map_err(|_| format!("Unexpected response: {text}"))
}
/// The query text with comments and string contents blanked out, so it can be
/// inspected for `;` and leading keywords without being fooled by them.
fn code_skeleton(q: &str) -> String {
    let c: Vec<char> = q.chars().collect();
    let (mut out, mut i) = (String::new(), 0);
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            q @ ('"' | '\'' | '`') => {
                out.push(' ');
                i += 1;
                while i < c.len() && c[i] != q {
                    i += if c[i] == '\\' { 2 } else { 1 };
                }
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}
/// A single expression (`db.users.find({})`) has a value to print; anything else
/// (`const …;`, a `{ … }` block, several statements) is a script that prints itself.
fn is_expression(q: &str) -> bool {
    let code = code_skeleton(q);
    let code = code.trim().trim_end_matches(';').trim();
    if code.is_empty() || code.starts_with('{') || code.contains(';') {
        return false;
    }
    let first = code.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').next().unwrap_or("");
    !["const", "let", "var", "for", "if", "while", "do", "try", "function", "class", "switch", "throw", "async"].contains(&first)
}
/// Not `eval`: code inside `eval` skips mongosh's async handling, so `find().limit()`
/// and un-awaited `bulkWrite` fail there. Code placed directly in the script works.
fn query_script(pre: &str, database: &str, query: &str) -> String {
    let head = format!("{pre}db = db.getSiblingDB({});\n", js(database));
    if is_expression(query) {
        let q = query.trim().trim_end_matches(';');
        format!(
            "{head}let __r = (\n{q}\n);\nif (__r && typeof __r.toArray === 'function') __r = __r.toArray();\nprint(EJSON.stringify(__r === undefined ? null : __r, null, 2));\n"
        )
    } else {
        format!("{head}{query}\n")
    }
}
#[tauri::command]
async fn mongo_query(
    store: State<'_, Store>,
    id: i64,
    database: String,
    user: String,
    authdb: String,
    password: Option<String>,
    query: String,
    confirm: bool,
) -> Result<String> {
    let query = query.trim().to_string();
    if database.trim().is_empty() || query.is_empty() || query.len() > 20000 {
        return Err("Choose a database and enter a query (up to 20,000 characters).".into());
    }
    let write = looks_like_write(&query);
    if write && !confirm {
        return Err("CONFIRM_WRITE".into());
    }
    let (target, ssh_pw, pre, remote) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let pw = mongo_password(&db, id, password)?;
        let remote = format!(
            "timeout 40 {}",
            mongo_shell(&check_cfg(&db, id, "mongo"), true, "--quiet --norc --file /dev/stdin")?
        );
        (t, p, mongo_preamble(user.trim(), &pw, &authdb)?, remote)
    };
    let script = query_script(&pre, database.trim(), &query);
    let res = mongo_run(target, ssh_pw, remote, script).await;
    let preview: String = query.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let note = format!(
        "mongo {}{} · {} · {}",
        if write { "write " } else { "" },
        database.trim(),
        preview,
        if res.is_ok() { "ok" } else { "failed" }
    );
    let _ = store.db()?.execute(
        "INSERT INTO activity(server,message) VALUES(?,?)",
        params![id, note],
    );
    res
}
#[derive(Default, Deserialize)]
struct DeployCfg {
    #[serde(default)]
    manager: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    runtime: String,
    #[serde(default)]
    standalone: bool,
    #[serde(default)]
    settings: String,
    remote: String,
    outdir: String,
    #[serde(default)]
    pm2: String,
    #[serde(default)]
    restart: String,
    #[serde(default)]
    envpath: String,
    /// Paths rsync must skip, one per line, relative to the build folder.
    #[serde(default)]
    exclude: String,
    /// Folder on this computer where "Back up now" saves copies of the remote folder.
    #[serde(default)]
    backup: String,
}
/// Turns the multi-line ignore list into rsync `--exclude=` arguments.
fn exclude_args(text: &str) -> Result<Vec<String>> {
    let mut out = vec![];
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line.len() > 200
            || line.chars().any(|c| c.is_control())
            || line.split('/').any(|p| p == "..")
        {
            return Err(format!("Ignore path not allowed: {line}"));
        }
        out.push(format!("--exclude={line}"));
    }
    if out.len() > 100 {
        return Err("Too many ignore paths (100 at most).".into());
    }
    Ok(out)
}
/// SSH starts a bare shell, so tools installed through nvm (pm2, node) are often
/// missing from PATH. Load nvm if present and append the usual install folders
/// (appended, so the server's own PATH still wins).
const NODE_PATH_SETUP: &str = r#"export NVM_DIR="${NVM_DIR:-$HOME/.nvm}"; [ -s "$NVM_DIR/nvm.sh" ] && . "$NVM_DIR/nvm.sh" >/dev/null 2>&1; for d in "$NVM_DIR"/versions/node/*/bin "$HOME/.npm-global/bin" "$HOME/.local/share/pnpm" "$HOME/.yarn/bin" /usr/local/bin /usr/local/lib/node_modules/.bin /usr/lib/node_modules/.bin; do [ -d "$d" ] && PATH="$PATH:$d"; done; "#;
fn login_shell(cmd: &str) -> String {
    format!("bash -lc {}", quote(&format!("{NODE_PATH_SETUP}{cmd}")))
}
fn restart_command(pm2: &str, restart: &str) -> String {
    if restart.trim().is_empty() {
        login_shell(&format!("pm2 restart {pm2}"))
    } else {
        login_shell(restart.trim())
    }
}
/// Restart command after a `.env` change: pm2, with fresh env vars.
fn env_restart_command(cfg: &DeployCfg) -> Result<String> {
    process_command(cfg, "restart", true)
}
fn load_cfg(db: &Connection, id: i64, service: &str) -> Result<DeployCfg> {
    let raw: String = db
        .query_row(
            "SELECT value FROM settings WHERE key=?",
            [format!("deploy.{id}.{service}")],
            |r| r.get(0),
        )
        .map_err(|_| "Save the deploy settings first.".to_owned())?;
    serde_json::from_str(&raw).map_err(err)
}
fn env_path(cfg: &DeployCfg) -> Result<String> {
    let p = if cfg.envpath.trim().is_empty() {
        format!("{}/.env", cfg.remote.trim().trim_end_matches('/'))
    } else {
        cfg.envpath.trim().to_string()
    };
    if safe_path(&p, true) {
        Ok(p)
    } else {
        Err("The .env path is invalid: use an absolute path (letters, digits . _ - /).".into())
    }
}
fn env_valid(content: &str) -> Result<()> {
    if content.len() > 200_000 {
        return Err("The file is larger than 200 KB.".into());
    }
    for (i, line) in content.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let t = t.strip_prefix("export ").unwrap_or(t).trim_start();
        let key = t.split('=').next().unwrap_or("");
        if !t.contains('=')
            || key.is_empty()
            || key.starts_with(|c: char| c.is_ascii_digit())
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(format!("Line {} is not KEY=value, a comment or blank.", i + 1));
        }
    }
    Ok(())
}
fn safe_path(s: &str, absolute: bool) -> bool {
    !s.is_empty()
        && s.starts_with('/') == absolute
        && s != "/"
        && !s.split('/').any(|p| p == "..")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}
fn tail(s: &str, n: usize) -> String {
    let v: Vec<&str> = s.lines().collect();
    v[v.len().saturating_sub(n)..].join("\n")
}
/// The lines of a tool's output that explain a failure (error/failed lines,
/// without repeats); falls back to the last lines when none say "error".
fn error_lines(text: &str, n: usize) -> String {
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
/// Does this package.json define a `build` script?
fn has_build_script(folder: &str) -> Result<bool> {
    let dir = fs::canonicalize(folder).map_err(err)?;
    let manifest = fs::read(dir.join("package.json"))
        .map_err(|_| "Choose a folder containing package.json".to_owned())?;
    let package: serde_json::Value = serde_json::from_slice(&manifest).map_err(err)?;
    Ok(package.pointer("/scripts/build").and_then(|v| v.as_str()).is_some())
}
/// Never uploaded when the whole source folder is deployed: the server keeps
/// its own installed packages, secrets, logs and git data.
const DOTNET_SKIPS: [&str; 3] = ["--exclude=appsettings*.json*", "--exclude=.env", "--exclude=.env.*"];
const SOURCE_DEPLOY_SKIPS: [&str; 5] = ["node_modules", ".git", "/.env", "/log", ".DS_Store"];
#[tauri::command]
async fn deploy_service(
    app: tauri::AppHandle,
    store: State<'_, Store>,
    id: i64,
    service: String,
    folder: String,
) -> Result<String> {
    let kind = kind_of(&store.db()?, id, &service).unwrap_or_default();
    if !["backend", "dotnet", "xray", "ui"].contains(&kind.as_str()) {
        return Err("Deploy is available for API, UI and Xray services only.".into());
    }
    let (target, ssh_pw, cfg) = {
        let db = store.db()?;
        let (t, p) = ssh_login(&db, id)?;
        let cfg = load_cfg(&db, id, &service)?;
        (t, p, cfg)
    };
    let (remote, outdir, pm2) = (
        cfg.remote.trim().trim_end_matches('/').to_string(),
        cfg.outdir.trim().trim_matches('/').to_string(),
        if kind == "ui" { String::new() } else { cfg.pm2.trim().to_string() },
    );
    // Only Node projects without a build script upload their source folder.
    let net = kind == "dotnet";
    let source_mode = !net && !has_build_script(&folder)?;
    let command = if kind == "ui" { restart_command("", &cfg.restart) } else { process_command(&cfg,"restart",false)? };
    if !safe_path(&remote, true)
        || (net && !remote.split('/').any(|s| !s.is_empty() && s != "."))
        || (!source_mode && !net && !safe_path(&outdir, false))
        || (kind != "ui" && pm2.is_empty())
        || !pm2.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
    {
        return Err("Deploy settings are invalid: use an absolute remote folder (letters, digits . _ - /), a relative build folder and a service name.".into());
    }
    let mut excludes: Vec<String> = if source_mode {
        SOURCE_DEPLOY_SKIPS.iter().map(|p| format!("--exclude={p}")).collect()
    } else {
        vec![]
    };
    if net { excludes.extend(DOTNET_SKIPS.map(String::from)); }
    excludes.extend(exclude_args(&cfg.exclude)?);
    let mut restarted = false;
    let result: Result<()> = async {
        let root = fs::canonicalize(&folder).map_err(err)?;
        let published;
        let out = if net {
            step(&app, "deploy", 1, 3, "Publishing .NET Release");
            published = publish(folder.clone(),cfg.project.clone(),cfg.runtime.clone(),cfg.standalone).await?;
            published.path().to_path_buf()
        } else if source_mode {
            step(&app, "deploy", 1, 3, "Checking files");
            root.clone()
        } else {
            step(&app, "deploy", 1, 3, "Building");
            build_service(folder.clone()).await?;
            fs::canonicalize(root.join(&outdir))
                .map_err(|_| format!("Build folder '{outdir}' was not found after the build."))?
        };
        if (!net && !out.starts_with(&root)) || !out.is_dir() {
            return Err("Build folder must be inside the source folder.".into());
        }
        step(&app, "deploy", 2, 3, "Uploading");
        let dest = if source_mode || net { remote.clone() } else { format!("{remote}/{outdir}") };
        let (t, pw, d) = (target.clone(), ssh_pw.clone(), dest.clone());
        let mk = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&t, &format!("mkdir -p {d}"), pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        if !mk.status.success() {
            return Err(format!("Could not create {dest}. {}", String::from_utf8_lossy(&mk.stderr).trim()));
        }
        let (t, pw, d) = (target.clone(), ssh_pw.clone(), dest.clone());
        let up = tauri::async_runtime::spawn_blocking(move || {
            let mut c = Command::new("rsync");
            c.args(["-rltz", "--human-readable", "--stats", "-e"])
                .arg(format!(
                    "ssh {}",
                    ssh_mux_opts(pw.is_some(), &t)
                        .iter()
                        .map(|o| if o.contains(' ') { format!("'{o}'") } else { o.clone() })
                        .collect::<Vec<_>>()
                        .join(" ")
                ))
                .args(&excludes)
                .arg(format!("{}/", out.display()))
                .arg(format!("{t}:{d}/"));
            run_cmd(c, pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(|e| format!("Could not run rsync: {e}"))?;
        if !up.status.success() {
            return Err(format!("Upload failed.\n{}", tail(String::from_utf8_lossy(&up.stderr).trim(), 6)));
        }
        // Static sites may omit the reload command.
        let restart = if kind == "ui" { cfg.restart.clone() } else { String::new() };
        if pm2.is_empty() && restart.trim().is_empty() {
            // Static UI files are served as soon as they are uploaded.
            step(&app, "deploy", 3, 3, "Done");
            return Ok(());
        }
        step(&app, "deploy", 3, 3, "Restarting the service");
        let (t, pw) = (target.clone(), ssh_pw.clone());
        let rs = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&t, &command, pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        if !rs.status.success() {
            let text = format!("{}\n{}", String::from_utf8_lossy(&rs.stderr), String::from_utf8_lossy(&rs.stdout));
            return Err(format!("Restart failed.\n{}", tail(text.trim(), 6)));
        }
        restarted = true;
        Ok(())
    }
    .await;
    let _ = store.db()?.execute(
        "INSERT INTO activity(server,message) VALUES(?,?)",
        params![id, format!("deploy {} · {}", svc_label(&store.db()?, id, &service), if result.is_ok() { "ok" } else { "failed" })],
    );
    result?;
    Ok(format!(
        "✔ Deployed to {target}:{}{}{}",
        if source_mode || net { remote.clone() } else { format!("{remote}/{outdir}") },
        if source_mode { "\n  No build script: uploaded the source folder (not node_modules, .git, .env, log)" } else { "" },
        if restarted { "\n  Service restarted" } else { "" }
    ))
}
/// Local time as 20261213-104530 (epoch seconds if `date` is unavailable).
fn stamp() -> String {
    Command::new("date")
        .arg("+%Y%m%d-%H%M%S")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
                .to_string()
        })
}
/// Folder-name safe version of a label.
fn slug(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let t = t.trim_matches('-').to_string();
    if t.is_empty() { "server".into() } else { t.chars().take(40).collect() }
}
/// The `-e` value rsync needs to reach a server the way this app's ssh does.
fn rsync_ssh(password: bool, t: &Target) -> String {
    format!(
        "ssh {}",
        ssh_mux_opts(password, t)
            .iter()
            .map(|o| if o.contains(' ') { format!("'{o}'") } else { o.clone() })
            .collect::<Vec<_>>()
            .join(" ")
    )
}
/// Where one service's backups live on this computer: <backup>/<server>-<service>/.
fn backup_dir(base: &str, server: &str, label: &str) -> Result<PathBuf> {
    let base = PathBuf::from(base.trim());
    if base.as_os_str().is_empty() || !base.is_absolute() || base.to_string_lossy().chars().any(|c| c.is_control()) {
        return Err("Choose the backup folder on this computer first.".into());
    }
    Ok(base.join(format!("{}-{}", slug(server), slug(label))))
}
/// Copies the remote folder (without node_modules) to <backup>/<server>-<service>/<time>/ on this computer.
#[tauri::command]
async fn backup_service(store: State<'_, Store>, id: i64, service: String) -> Result<String> {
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
        return Err("Set the remote folder first: use an absolute path (letters, digits . _ - /).".into());
    }
    let parent = backup_dir(&cfg.backup, &server, &label)?;
    fs::create_dir_all(&parent).map_err(|e| format!("Could not create the backup folder: {e}"))?;
    let dest = parent.join(stamp());
    // create_dir (not _all) so an existing copy is never mixed with a new one.
    fs::create_dir(&dest).map_err(|e| format!("Could not create {}: {e}", dest.display()))?;
    let (t, pw, d, r) = (target.clone(), ssh_pw.clone(), dest.clone(), remote.clone());
    let run = tauri::async_runtime::spawn_blocking(move || {
        let mut c = Command::new("rsync");
        c.args(["-rltpz", "--human-readable", "--stats", "--exclude=node_modules", "-e"])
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
            let text = format!("{}\n{}", String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout));
            Err(format!("Backup failed.\n{}", error_lines(text.trim(), 6)))
        }
        Err(e) => Err(format!("Could not run rsync: {e}")),
    };
    let ok = out.is_ok();
    log_activity(&store, id, format!("backup {label} · {}", if ok { "ok" } else { "failed" }));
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
    Ok(format!("✔ Saved {target}:{remote} to {}\n{}", dest.display(), facts.join("\n")).trim_end().to_string())
}
/// A backup folder name is the time stamp made by `stamp()`: digits and dashes only.
fn valid_stamp(n: &str) -> bool {
    !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}
/// The backups saved for a service, newest first.
#[tauri::command]
fn backup_list(store: State<'_, Store>, id: i64, service: String, folder: String) -> Result<Vec<String>> {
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
async fn restore_service(store: State<'_, Store>, id: i64, service: String, name: String) -> Result<String> {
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
    let pm2 = if kind == "ui" { String::new() } else { cfg.pm2.trim().to_string() };
    let command = if kind == "ui" { restart_command("", &cfg.restart) } else { process_command(&cfg,"restart",false)? };
    let net = kind == "dotnet";
    if !safe_path(&remote, true) {
        return Err("Deploy settings are invalid: check the remote folder and the pm2 process name.".into());
    }
    let src = backup_dir(&cfg.backup, &server, &label)?.join(&name);
    if !src.is_dir() {
        return Err(format!("Backup {name} was not found in {}.", cfg.backup.trim()));
    }
    let result: Result<()> = async {
        let (t, pw, s, r) = (target.clone(), ssh_pw.clone(), src.clone(), remote.clone());
        let up = tauri::async_runtime::spawn_blocking(move || {
            let mut c = Command::new("rsync");
            if net { c.args(DOTNET_SKIPS); }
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
            let text = format!("{}\n{}", String::from_utf8_lossy(&up.stderr), String::from_utf8_lossy(&up.stdout));
            return Err(format!("Restore failed.\n{}", error_lines(text.trim(), 6)));
        }
        let restart = if kind == "ui" { cfg.restart.clone() } else { String::new() };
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
            let text = format!("{}\n{}", String::from_utf8_lossy(&rs.stderr), String::from_utf8_lossy(&rs.stdout));
            return Err(format!("Files were restored but the restart failed.\n{}", error_lines(text.trim(), 6)));
        }
        Ok(())
    }
    .await;
    log_activity(&store, id, format!("restore {label} {name} · {}", if result.is_ok() { "ok" } else { "failed" }));
    result?;
    let restarted = kind != "ui" || !cfg.restart.trim().is_empty();
    Ok(format!(
        "✔ Restored backup {name} to {target}:{remote}{}",
        if restarted { "\n  Service restarted" } else { "" }
    ))
}
fn env_target(store: &Store, id: i64, service: &str) -> Result<(Target, Option<String>, DeployCfg)> {
    let db = store.db()?;
    let kind = kind_of(&db, id, service).unwrap_or_default();
    if !["backend", "dotnet", "xray"].contains(&kind.as_str()) {
        return Err("The .env editor is available for API and Xray services only.".into());
    }
    let (t, p) = ssh_login(&db, id)?;
    Ok((t, p, load_cfg(&db, id, service)?))
}
/// Display name of a service: the custom name, or the key for built-ins.
fn svc_label(db: &Connection, id: i64, service: &str) -> String {
    load_custom(db, id)
        .into_iter()
        .find(|c| c.key == service)
        .map_or(service.to_string(), |c| c.name)
}
fn log_activity(store: &Store, id: i64, msg: String) {
    if let Ok(db) = store.db() {
        let _ = db.execute("INSERT INTO activity(server,message) VALUES(?,?)", params![id, msg]);
    }
}
#[tauri::command]
async fn env_read(store: State<'_, Store>, id: i64, service: String) -> Result<String> {
    let (target, pw, cfg) = env_target(&store, id, &service)?;
    let json = kind_of(&store.db()?,id,&service).as_deref()==Some("dotnet");
    let path = if json { json_path(&cfg)? } else { env_path(&cfg)? };
    let out = tauri::async_runtime::spawn_blocking(move || {
        ssh_run(&target, &format!("head -c 200001 {path}"), pw.as_deref(), None)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    if !out.status.success() {
        return Err(format!("Could not read the file. {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    if out.stdout.len() > 200_000 {
        return Err("The file is larger than 200 KB; edit it on the server instead.".into());
    }
    log_activity(&store, id, format!("{} · configuration loaded", store.db().map_or(service.clone(), |d| svc_label(&d, id, &service))));
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
#[tauri::command]
async fn env_write(
    store: State<'_, Store>,
    id: i64,
    service: String,
    content: String,
    create: Option<bool>,
    restart: bool,
) -> Result<String> {

    let mut content = content.replace("\r\n", "\n");
    if !content.ends_with('\n') {
        content.push('\n');
    }
    let (target, pw, cfg) = env_target(&store, id, &service)?;
    let json = kind_of(&store.db()?,id,&service).as_deref()==Some("dotnet");
    let path = if json { json_path(&cfg)? } else { env_path(&cfg)? };
    if json { validate_json(&content)?; } else { env_valid(&content)?; }
    let create_only = json && create.unwrap_or(false);
    // Validate the service before changing the file.
    let restart_cmd = if restart { Some(env_restart_command(&cfg)?) } else { None };
    let script = r#"set -e
umask 077
f=@F@
[ ! -L "$f" ] || { echo "Cannot edit a symbolic link" >&2; exit 1; }
if [ @CREATE@ = yes ]; then
  mkdir -p "$(dirname "$f")"
  [ ! -e "$f" ] || { echo "File already exists. Load it first." >&2; exit 1; }
fi
b=""
if [ -f "$f" ]; then b="$f.bak-$(date +%Y%m%d-%H%M%S)-$$"; cp -p "$f" "$b"; fi
t=$(mktemp "$f.tmp.XXXXXX")
trap 'rm -f "$t"' EXIT
cat > "$t"
if [ -f "$f" ]; then chmod --reference="$f" "$t"; chown --reference="$f" "$t" 2>/dev/null || true; else chmod 600 "$t"; fi
if [ @CREATE@ = yes ]; then ln "$t" "$f"; else mv "$t" "$f"; fi
echo "Saved $f${b:+ (backup: $b)}""#
        .replace("@CREATE@", if create_only {"yes"} else {"no"}).replace("@F@", &path);
    let (t, p) = (target.clone(), pw.clone());
    let out = tauri::async_runtime::spawn_blocking(move || {
        ssh_run(&t, &format!("sh -c {}", quote(&script)), p.as_deref(), Some(content))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    if !out.status.success() {
        log_activity(&store, id, format!("{} · configuration save failed", store.db().map_or(service.clone(), |d| svc_label(&d, id, &service))));
        return Err(format!("Save failed. {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let mut log = String::from_utf8_lossy(&out.stdout).trim().to_string();
    log_activity(&store, id, format!("{} · configuration updated", store.db().map_or(service.clone(), |d| svc_label(&d, id, &service))));
    if let Some(cmd) = restart_cmd {
        let rs = tauri::async_runtime::spawn_blocking(move || ssh_run(&target, &cmd, pw.as_deref(), None))
            .await
            .map_err(err)?
            .map_err(err)?;
        log.push_str("\n▶ Restart\n");
        log.push_str(&tail(&String::from_utf8_lossy(&rs.stdout), 12));
        if !rs.status.success() {
            return Err(format!("{log}\n✖ Saved, but restart failed. {}", String::from_utf8_lossy(&rs.stderr).trim()));
        }
    }
    Ok(log)
}
fn find_dotnet() -> PathBuf {
    let mut dirs = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/share/dotnet"),
    ]);
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".dotnet"));
        dirs.push(home.join("Library/Application Support/dotnetup/dotnet"));
    }
    dirs.into_iter()
        .map(|d| d.join("dotnet"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("dotnet"))
}
/// Newest file with `ext` under `dir` (up to `depth` levels down) modified since `since`.
fn newest_since(dir: &Path, ext: &str, since: std::time::SystemTime, depth: u8) -> Option<(PathBuf, u64)> {
    let mut best: Option<(PathBuf, u64, std::time::SystemTime)> = None;
    for e in fs::read_dir(dir).ok()?.filter_map(|e| e.ok()) {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_lowercase();
        let found = if p.is_dir() {
            if depth == 0 || name.starts_with('.') || name == "node_modules" {
                None
            } else {
                newest_since(&p, ext, since, depth - 1).and_then(|(p, l)| {
                    Some((p.clone(), l, fs::metadata(&p).ok()?.modified().ok()?))
                })
            }
        } else if name.ends_with(ext) {
            let m = e.metadata().ok()?;
            let t = m.modified().ok()?;
            (t >= since).then(|| (p, m.len(), t))
        } else {
            None
        };
        if let Some(f) = found {
            if best.as_ref().map_or(true, |b| f.2 > b.2) {
                best = Some(f);
            }
        }
    }
    best.map(|(p, l, _)| (p, l))
}
/// Copies a finished build into the shared release folder, if one is set.
fn to_release(src: &Path, release: &Option<String>) -> Result<String> {
    let Some(dir) = release.as_deref().filter(|d| !d.trim().is_empty()) else {
        return Ok(String::new());
    };
    let dir = fs::canonicalize(dir).map_err(|_| "The release folder no longer exists.".to_owned())?;
    if !dir.is_dir() {
        return Err("The release folder is not a folder.".into());
    }
    let name = src.file_name().ok_or("Bad file name.")?;
    let dest = dir.join(name);
    fs::copy(src, &dest).map_err(err)?;
    Ok(format!("\n✔ Copied to release folder:\n  {}", dest.display()))
}
#[derive(Serialize, Clone)]
struct Progress<'a> {
    job: &'a str,
    n: u8,
    of: u8,
    label: &'a str,
}
fn step(app: &tauri::AppHandle, job: &str, n: u8, of: u8, label: &str) {
    let _ = app.emit("progress", Progress { job, n, of, label });
}
fn find_docker() -> PathBuf {
    [
        "/usr/local/bin/docker",
        "/opt/homebrew/bin/docker",
        "/Applications/Docker.app/Contents/Resources/bin/docker",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.exists())
    .unwrap_or_else(|| PathBuf::from("docker"))
}
/// Checks that Docker is installed and its engine is running.
fn docker_check(bin: &Path, wait: std::time::Duration) -> Result<()> {
    let mut child = match Command::new(bin)
        .args(["info", "--format", "{{.ServerVersion}}"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("Docker is not installed. Install Docker Desktop, start it, then click Build EXE again.".into())
        }
        Err(e) => return Err(format!("Could not run Docker: {e}")),
    };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait().map_err(err)? {
            Some(st) if st.success() => return Ok(()),
            Some(_) => {
                return Err("Docker is not running. Start Docker Desktop, wait until it says it is running, then click Build EXE again.".into())
            }
            None if start.elapsed() > wait => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Docker is not responding. Wait for Docker Desktop to finish starting, then click Build EXE again.".into());
            }
            None => std::thread::sleep(std::time::Duration::from_millis(150)),
        }
    }
}
fn find_iss(root: &Path) -> Option<PathBuf> {
    let mut found = None;
    for depth1 in fs::read_dir(root).ok()?.filter_map(|e| e.ok()) {
        let p = depth1.path();
        let name = depth1.file_name().to_string_lossy().into_owned();
        if p.is_file() && name.ends_with(".iss") {
            return Some(p);
        }
        if p.is_dir() && !name.starts_with('.') && !["bin", "obj", "publish", "node_modules", "releases"].contains(&name.as_str()) {
            if let Ok(rd) = fs::read_dir(&p) {
                for f in rd.filter_map(|e| e.ok()) {
                    if f.file_name().to_string_lossy().ends_with(".iss") && found.is_none() {
                        found = Some(f.path());
                    }
                }
            }
        }
    }
    found
}
/// Publishes the Windows app to a temporary folder, wraps it in a single
/// Setup .exe with Inno Setup (Wine in Docker), then removes the temporary folder.
#[tauri::command]
async fn build_windows_installer(
    app: tauri::AppHandle,
    folder: String,
    project: String,
    release: Option<String>,
) -> Result<String> {
    let root = fs::canonicalize(folder).map_err(err)?;
    let proj = fs::canonicalize(project).map_err(err)?;
    if !root.is_dir()
        || !proj.is_file()
        || !proj.starts_with(&root)
        || proj.extension() != Some(std::ffi::OsStr::new("csproj"))
    {
        return Err("Choose a .csproj project file inside the source folder.".into());
    }
    let iss = find_iss(&root).ok_or("No Inno Setup script (.iss) found in the source folder.")?;
    let report_root = root.clone();

    let started = std::time::SystemTime::now() - std::time::Duration::from_secs(2);
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        // Fail fast, before the long publish step, if Docker is not up.
        docker_check(&find_docker(), std::time::Duration::from_secs(20))?;
        let staging = tempfile::Builder::new().prefix(".server-manager-stage-")
            .tempdir_in(&root).map_err(err)?;
        let stage = staging.path();
        step(&app, "win", 1, 3, "Publishing the app");
        let r = (|| -> Result<()> {
            let out = Command::new(find_dotnet())
                .arg("publish")
                .arg(&proj)
                .args(["-c", "Release", "-r", "win-x64", "--self-contained", "true"])
                .arg("-p:EnableWindowsTargeting=true")
                .arg("-o")
                .arg(&stage)
                .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
                .current_dir(&root)
                .output()
                .map_err(|e| format!("Could not run dotnet (is the .NET SDK installed?): {e}"))?;
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            if !out.status.success() {
                return Err(format!("Publish failed.\n{}", error_lines(&text, 6)));
            }
            step(&app, "win", 2, 3, "Checking published executable");
            if !fs::read_dir(&stage).map_err(err)?.flatten().any(|entry| {
                entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            }) {
                return Err("The published project did not produce a Windows executable.".into());
            }
            step(&app, "win", 3, 3, "Building the installer");
            let iss_dir = iss.parent().unwrap_or(&root);
            let depth = iss_dir.strip_prefix(&root).map_or(0, |p| p.components().count());
            let src = format!("{}{}", "..\\".repeat(depth), stage.file_name().unwrap().to_string_lossy());
            let rel = iss
                .strip_prefix(&root)
                .map_err(err)?
                .to_string_lossy()
                .replace('\\', "/");
            let out = Command::new(find_docker())
                .args(["run", "--rm", "--platform", "linux/amd64", "-v"])
                .arg(format!("{}:/work", root.display()))
                .arg("amake/innosetup")
                .arg(format!("/DPublishSource={src}"))
                .arg(rel)
                .output()
                .map_err(|e| format!("Could not run Docker: {e}"))?;
            let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            if !out.status.success() {
                return Err(format!("Installer build failed.\n{}", error_lines(&text, 6)));
            }
            Ok(())
        })();

        r
    })
    .await
    .map_err(err)??;
    // the installer script writes into <source folder>/releases
    Ok(match newest_since(&report_root.join("releases"), ".exe", started, 0) {
        Some((path, len)) => {
            let copied = to_release(&path, &release)?;
            format!(
                "✔ Installer built ({:.1} MB)\n  {}{}",
                len as f64 / 1_048_576.0,
                path.display(),
                copied
            )
        }
        None => return Err("The build finished but no new .exe was found in the releases folder. Check the installer script's output folder.".into()),
    })
}
#[derive(Serialize, Debug, PartialEq)]
struct RemoteEntry {
    name: String,
    /// "dir", "file" or "other"
    kind: String,
    size: u64,
    mtime: i64,
    mode: String,
    link: bool,
}
#[derive(Serialize)]
struct RemoteDir {
    path: String,
    entries: Vec<RemoteEntry>,
    truncated: bool,
}
const LIST_LIMIT: usize = 5000;
fn remote_path_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 4096 && !p.chars().any(|c| c.is_control())
}
/// Parses `pwd -P` + NUL-separated `find -printf '%y\t%Y\t%s\t%T@\t%m\t%f\0'` output.
fn parse_listing(raw: &[u8]) -> Result<RemoteDir> {
    let nl = raw.iter().position(|&b| b == b'\n').ok_or("Unexpected reply from the server.")?;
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
            mtime: mt.split('.').next().and_then(|v| v.parse().ok()).unwrap_or(0),
            mode: mode.to_string(),
            link,
        });
    }
    Ok(RemoteDir { path, entries, truncated })
}
/// Lists one folder on the server (empty path = the login user's home).
#[tauri::command]
async fn fs_list(store: State<'_, Store>, id: i64, path: String) -> Result<RemoteDir> {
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
    let out = tauri::async_runtime::spawn_blocking(move || ssh_run(&target, &remote, pw.as_deref(), None))
        .await
        .map_err(err)?
        .map_err(err)?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if e.is_empty() { "Could not open that folder.".into() } else { e });
    }
    parse_listing(&out.stdout)
}
fn scp_command(target: &Target, password: bool) -> Command {
    let mut c = Command::new("scp");
    c.args(["-r", "-p", "-q"]).args(ssh_mux_opts(password, target));
    c
}
fn clean_name(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains('/') && !n.chars().any(|c| c.is_control())
}
/// Sets a private key file to owner-only (chmod 600), which ssh requires.
/// Only runs when the user clicks "Fix permissions" in the server dialog.
#[tauri::command]
fn fix_key_permissions(path: String) -> Result<()> {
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
/// Copies a file or folder from the server into a local folder.
/// Returns Err("EXISTS:<name>") when it would replace something and `overwrite` is false.
#[tauri::command]
async fn fs_download(
    store: State<'_, Store>,
    id: i64,
    remote: String,
    local_dir: String,
    overwrite: bool,
) -> Result<String> {
    if !remote.starts_with('/') || !remote_path_ok(&remote) {
        return Err("Choose a file or folder on the server.".into());
    }
    let name = remote.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string();
    if !clean_name(&name) {
        return Err("That item cannot be downloaded.".into());
    }
    let dir = fs::canonicalize(&local_dir).map_err(|_| "The download folder does not exist.".to_owned())?;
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
    log_activity(&store, id, format!("download {remote} · {}", if ok { "ok" } else { "failed" }));
    if !ok {
        return Err(format!("Download failed. {}", String::from_utf8_lossy(&res.stderr).trim()));
    }
    Ok(format!("Downloaded {name} to {}", dest.display()))
}
/// Copies a local file or folder into a folder on the server.
/// Returns Err("EXISTS:<name>") when it would replace something and `overwrite` is false.
#[tauri::command]
async fn fs_upload(
    store: State<'_, Store>,
    id: i64,
    local: String,
    remote_dir: String,
    overwrite: bool,
) -> Result<String> {
    if !remote_dir.starts_with('/') || !remote_path_ok(&remote_dir) {
        return Err("Open a folder on the server first.".into());
    }
    let src = fs::canonicalize(&local).map_err(|_| "That local file no longer exists.".to_owned())?;
    let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    if !clean_name(&name) {
        return Err("That item cannot be uploaded (unsupported name).".into());
    }
    let base = remote_dir.trim_end_matches('/');
    let (target, pw) = ssh_login(&store.db()?, id)?;
    if !overwrite {
        let probe = format!("[ -e {} ] && echo EXISTS || true", quote(&format!("{base}/{name}")));
        let (t, p) = (target.clone(), pw.clone());
        let out = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&t, &format!("sh -c {}", quote(&probe)), p.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        if !out.status.success() {
            return Err(format!("Could not check the server. {}", String::from_utf8_lossy(&out.stderr).trim()));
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
    log_activity(&store, id, format!("upload {name} to {base} · {}", if ok { "ok" } else { "failed" }));
    if !ok {
        return Err(format!("Upload failed. {}", String::from_utf8_lossy(&res.stderr).trim()));
    }
    Ok(format!("Uploaded {name} to {base}/"))
}
/// One interactive ssh session running on a pseudo-terminal.
struct Term {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    helper: Option<PathBuf>,
}
#[derive(Default)]
struct Terms(Mutex<HashMap<u32, Term>>);
static NEXT_TERM: AtomicU32 = AtomicU32::new(1);
#[derive(Serialize)]
struct TermOpened {
    id: u32,
    /// The SOCKS5 proxy this session goes through, if any.
    proxy: Option<String>,
}
#[derive(Serialize, Clone)]
struct TermData {
    id: u32,
    data: String,
}
fn end_term(app: &tauri::AppHandle, id: u32) {
    let removed = app.state::<Terms>().0.lock().ok().and_then(|mut m| m.remove(&id));
    if let Some(mut t) = removed {
        let _ = t.child.kill();
        if let Some(h) = t.helper {
            let _ = fs::remove_file(h);
        }
    }
}
/// Opens a terminal on a pty: `ssh` to the given server, or (with no server)
/// the user's own login shell on this computer. Output is streamed as
/// `term-data` events (base64); a `term-exit` event is sent when it ends.
#[tauri::command]
fn term_open(
    app: tauri::AppHandle,
    store: State<Store>,
    terms: State<Terms>,
    id: Option<i64>,
    // For a local shell: the server picked on the page, whose "connect directly" setting applies.
    context: Option<i64>,
    cols: u16,
    rows: u16,
) -> Result<TermOpened> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let pair = native_pty_system()
        .openpty(PtySize { rows: rows.max(2), cols: cols.max(10), pixel_width: 0, pixel_height: 0 })
        .map_err(err)?;
    let mut helper: Option<PathBuf> = None;
    let mut proxy_used: Option<String> = None;
    let mut cmd = match id {
        Some(id) => {
            let (target, pw) = ssh_login(&store.db()?, id)?;
            proxy_used = target.proxy.clone();
            // Interactive: prompts (password, passphrase) may reach the terminal.
            let mut opts = ssh_opts(true, &target);
            if pw.is_none() {
                for o in opts.iter_mut().filter(|o| o.as_str() == "StrictHostKeyChecking=yes") {
                    *o = "StrictHostKeyChecking=ask".into();
                }
            }
            let mut cmd = CommandBuilder::new("ssh");
            cmd.args(opts);
            cmd.args(["-tt", "--", target.dest.as_str()]);
            if let Some(p) = &pw {
                let h = askpass_file().map_err(err)?;
                cmd.env("SSH_ASKPASS", &h);
                cmd.env("SSH_ASKPASS_REQUIRE", "force");
                cmd.env("SERVER_MANAGER_SSH_PASS", p);
                helper = Some(h);
            }
            cmd
        }
        None => {
            // Local shell: the user's login shell, started in their home folder.
            let shell = if cfg!(windows) {
                "powershell.exe".to_string()
            } else {
                std::env::var("SHELL")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "/bin/zsh".into())
            };
            let mut cmd = CommandBuilder::new(shell);
            if cfg!(unix) {
                cmd.arg("-l");
            }
            if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
                cmd.cwd(home);
            }
            // With the proxy switch on, tools like curl and git use it too.
            let db = store.db()?;
            let (addr, on) = load_proxy(&db);
            let direct = context.map_or(false, |c| skips_proxy(&db, c));
            if on && !direct && clean_proxy(&addr).is_ok() {
                let url = format!("socks5h://{addr}");
                for k in ["ALL_PROXY", "all_proxy"] {
                    cmd.env(k, &url);
                }
                for k in ["NO_PROXY", "no_proxy"] {
                    cmd.env(k, "localhost,127.0.0.1,::1");
                }
                proxy_used = Some(addr);
            }
            // Apps started from Finder have no locale; keep UTF-8 working.
            if std::env::var_os("LANG").is_none() {
                cmd.env("LANG", "en_US.UTF-8");
            }
            cmd
        }
    };
    cmd.env("TERM", "xterm-256color");
    let child = pair.slave.spawn_command(cmd).map_err(|e| {
        if let Some(h) = &helper {
            let _ = fs::remove_file(h);
        }
        format!("Could not start ssh: {e}")
    })?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(err)?;
    let writer = pair.master.take_writer().map_err(err)?;
    let tid = NEXT_TERM.fetch_add(1, Ordering::SeqCst);
    terms
        .0
        .lock()
        .map_err(err)?
        .insert(tid, Term { writer, master: pair.master, child, helper });
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let _ = app.emit("term-data", TermData { id: tid, data: STANDARD.encode(&buf[..n]) });
                }
            }
        }
        end_term(&app, tid);
        let _ = app.emit("term-exit", tid);
    });
    Ok(TermOpened { id: tid, proxy: proxy_used })
}
#[tauri::command]
fn term_write(terms: State<Terms>, id: u32, data: String) -> Result<()> {
    let mut m = terms.0.lock().map_err(err)?;
    let t = m.get_mut(&id).ok_or("The terminal session has ended.")?;
    t.writer.write_all(data.as_bytes()).map_err(err)?;
    t.writer.flush().map_err(err)
}
#[tauri::command]
fn term_resize(terms: State<Terms>, id: u32, cols: u16, rows: u16) -> Result<()> {
    let m = terms.0.lock().map_err(err)?;
    if let Some(t) = m.get(&id) {
        t.master
            .resize(PtySize { rows: rows.max(2), cols: cols.max(10), pixel_width: 0, pixel_height: 0 })
            .map_err(err)?;
    }
    Ok(())
}
#[tauri::command]
fn term_close(app: tauri::AppHandle, id: u32) {
    end_term(&app, id);
}
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            fs::create_dir_all(&dir)?;
            let imported = dir.join("imported-accounts.json");
            if imported.exists() {
                let accounts = serde_json::from_slice(&fs::read(imported)?)?;
                let _ = IMPORTED_ACCOUNTS.set(accounts);
            }
            let store = Store(Path::new(&dir).join("manager.sqlite"));
            initialize(&store.db()?)?;
            app.manage(store);
            app.manage(Terms::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            servers,
            save_server,
            delete_server,
            clear_password,
            save_mongo,
            clear_mongo_password,
            redis_save,
            redis_forget,
            redis_check,
            mongo_backup,
            mongo_backup_dir,
            mongo_backup_list,
            mongo_restore,
            mongo_databases,
            mongo_query,
            deploy_service,
            backup_service,
            backup_list,
            restore_service,
            env_read,
            env_write,
            setting,
            save_setting,
            history,
            build_mac,
            backend::check_publish,
            postgres::postgres_action,
            postgres::postgres_backups,
            backend::process_action,
            build_service,
            build_windows_installer,
            fs_list,
            fs_download,
            fs_upload,
            proxy_get,
            proxy_set,
            fix_key_permissions,
            term_open,
            term_write,
            term_resize,
            term_close
        ])
        .run(tauri::generate_context!())
        .expect("Unable to start Server Manager")
}
#[cfg(test)]
mod tests {
    use super::*;
    fn mem() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        db
    }
    fn c(key: &str, name: &str, kind: &str) -> Custom {
        Custom { key: key.into(), name: name.into(), kind: kind.into() }
    }
    #[test]
    fn builtin_api_and_database_services() {
        let db = Connection::open_in_memory().unwrap();
        initialize(&db).unwrap();
        for key in ["postgres", "dotnet", "backend"] {
            assert_eq!(kind_of(&db, 1, key).as_deref(), Some(key));
        }
    }
    #[test]
    fn custom_services_keep_keys_and_clean_up() {
        let db = mem();
        store_custom(&db, 1, vec![c("", "Client Backend", "backend"), c("", "Redis", "other")]).unwrap();
        let first = load_custom(&db, 1);
        assert_eq!(first[0].key, "c1");
        assert_eq!(first[1].key, "c2");
        assert_eq!(kind_of(&db, 1, "c2").as_deref(), Some("other"));
        assert_eq!(kind_of(&db, 1, "mongo").as_deref(), Some("mongo"));
        assert_eq!(kind_of(&db, 1, "c9"), None);
        assert_eq!(kind_of(&db, 2, "c1"), None);
        db.execute("INSERT INTO settings VALUES('deploy.1.c2','{}')", []).unwrap();
        // Forged key "mongo" is re-keyed; c1 keeps its key; c2 removed.
        store_custom(&db, 1, vec![c("c1", "Client Backend", "backend"), c("mongo", "Evil", "ui")]).unwrap();
        let now = load_custom(&db, 1);
        assert_eq!(now[0].key, "c1");
        assert_eq!(now[1].key, "c3");
        let left: i64 = db
            .query_row("SELECT count(*) FROM settings WHERE key='deploy.1.c2'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }
    #[test]
    fn custom_validation_and_probe() {
        assert!(validate_custom(&[c("", "", "backend")]).is_err());
        assert!(validate_custom(&[c("", "A", "unknown")]).is_err());
        let db = mem();
        for kind in BUILTIN {
            let rows = vec![c("", "Test", kind)];
            validate_custom(&rows).unwrap();
            store_custom(&db, 1, rows).unwrap();
            let key = load_custom(&db, 1)[0].key.clone();
            assert_eq!(kind_of(&db, 1, &key).as_deref(), Some(kind));
        }
        assert!(validate_custom(&[c("", "A", "ui"), c("", "a", "other")]).is_err());
        assert!(validate_custom(&[c("", "A", "ui"), c("", "B", "other")]).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn one_off_ssh_commands_share_a_connection() {
        use std::os::unix::fs::PermissionsExt;
        let direct = Target { dest: "u@h".into(), key: None, proxy: None };
        let via = Target { dest: "u@h".into(), key: None, proxy: Some("127.0.0.1:2080".into()) };
        let a = ssh_mux_opts(false, &direct);
        let b = ssh_mux_opts(false, &via);
        assert!(a.contains(&"ControlMaster=auto".to_string()) && a.contains(&"ControlPersist=5m".to_string()));
        let path = |v: &Vec<String>| v.iter().find(|o| o.starts_with("ControlPath=")).cloned().unwrap();
        // Proxy and direct connections never share a socket; sockets stay short and private.
        assert_ne!(path(&a), path(&b));
        assert!(path(&a).len() < 90 && path(&a).ends_with("-%C"));
        let dir = mux_dir().unwrap();
        assert_eq!(fs::metadata(dir).unwrap().permissions().mode() & 0o077, 0);
        // The interactive terminal keeps its own connection.
        assert!(!ssh_opts(true, &direct).iter().any(|o| o.starts_with("Control")));
    }
    #[test]
    fn mongo_runs_in_docker_or_on_host() {
        let host = CheckCfg { mode: "host".into(), ..Default::default() };
        assert_eq!(mongo_shell(&host, false, "--quiet").unwrap(), "mongosh --quiet");
        let docker = CheckCfg::default();
        assert_eq!(mongo_shell(&docker, true, "x").unwrap(), "docker exec -i mongo mongosh x");
        let bad = CheckCfg { container: "a;b".into(), ..Default::default() };
        assert!(mongo_shell(&bad, false, "x").is_err());
    }
    #[test]
    fn restore_names_and_dirs_are_checked() {
        assert!(valid_stamp("20261213-104530") && valid_stamp("1765600000"));
        assert!(!valid_stamp("") && !valid_stamp("../etc") && !valid_stamp("a/b") && !valid_stamp("2026 12"));
        assert!(backup_dir("relative/path", "s", "API").is_err());
        assert!(backup_dir("", "s", "API").is_err());
        assert_eq!(backup_dir("/b", "VPN MY", "API").unwrap(), PathBuf::from("/b/VPN-MY-API"));
    }
    #[test]
    fn backup_names_are_folder_safe() {
        assert_eq!(slug("VPN MY (Main server)"), "VPN-MY--Main-server");
        assert_eq!(slug("../.."), "server");
        assert_eq!(slug("API"), "API");
        let t = stamp();
        assert!(!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'-'));
    }
    #[test]
    fn env_restart_prefers_pm2() {
        let cfg = |pm2: &str, restart: &str| DeployCfg {
            remote: "/r".into(),
            outdir: "dist".into(),
            pm2: pm2.into(),
            restart: restart.into(),
            envpath: String::new(),
            exclude: String::new(),
            backup: String::new(),
            ..Default::default()
        };
        let c = env_restart_command(&cfg("my-api", "docker restart x")).unwrap();
        assert!(c.starts_with("bash -lc '") && c.ends_with("pm2 restart my-api --update-env'"));
        // nvm and the usual node folders are loaded before pm2 runs.
        assert!(c.contains("nvm.sh") && c.contains("/usr/local/bin"));
        assert!(restart_command("my-api", "").ends_with("pm2 restart my-api'"));
        assert!(restart_command("my-api", "docker restart x").ends_with("docker restart x'"));
        assert!(env_restart_command(&cfg("", "docker restart x")).is_err());
        assert!(env_restart_command(&cfg("a;rm -rf /", "")).is_err());
    }
    #[test]
    fn listing_parses_types_and_names() {
        let mut raw = b"/var/www\n".to_vec();
        raw.extend(b"d\td\t4096\t1700000000.5\t755\tapp\0");
        raw.extend(b"f\tf\t12\t1700000001.0\t644\tmy file.txt\0");
        raw.extend(b"l\td\t7\t1700000002.0\t777\tcurrent\0");
        raw.extend(b"l\tN\t7\t1700000003.0\t777\tbroken\0");
        raw.extend(b"f\tf\t1\t1.0\t600\ttab\tname\0");
        let d = parse_listing(&raw).unwrap();
        assert_eq!(d.path, "/var/www");
        assert_eq!(d.entries.len(), 5);
        assert_eq!(d.entries[0].kind, "dir");
        assert_eq!(d.entries[1].name, "my file.txt");
        assert_eq!(d.entries[1].size, 12);
        assert_eq!(d.entries[2].kind, "dir");
        assert!(d.entries[2].link);
        assert_eq!(d.entries[3].kind, "other");
        assert_eq!(d.entries[4].name, "tab\tname");
        assert!(!d.truncated);
        assert!(parse_listing(b"no newline").is_err());
    }
    #[test]
    fn file_names_are_checked() {
        assert!(clean_name("a b.txt"));
        assert!(!clean_name(".."));
        assert!(!clean_name("a/b"));
        assert!(!clean_name("a\nb"));
        assert!(remote_path_ok("/root/my dir"));
        assert!(!remote_path_ok("/a\nb"));
    }
    #[test]
    fn proxy_address_and_options() {
        assert_eq!(clean_proxy(" socks5://127.0.0.1:2080 ").unwrap(), "127.0.0.1:2080");
        assert_eq!(clean_proxy("proxy.local:1080").unwrap(), "proxy.local:1080");
        for bad in ["", "127.0.0.1", ":2080", "a b:1", "x:0", "x:70000", "-oFoo:1", "a;b:1", "h:1 %h"] {
            assert!(clean_proxy(bad).is_err(), "{bad}");
        }
        let mut t = Target { dest: "u@h".into(), key: None, proxy: None };
        assert!(!ssh_opts(false, &t).iter().any(|o| o.contains("ProxyCommand")));
        t.proxy = Some("127.0.0.1:2080".into());
        assert!(ssh_opts(false, &t).contains(&"ProxyCommand=nc -X 5 -x 127.0.0.1:2080 %h %p".to_string()));
        let db = mem();
        assert_eq!(load_proxy(&db), ("127.0.0.1:2080".to_string(), false));
        store_proxy(&db, "10.0.0.5:1080", true).unwrap();
        assert_eq!(load_proxy(&db), ("10.0.0.5:1080".to_string(), true));
        store_proxy(&db, "10.0.0.5:1080", false).unwrap();
        assert!(!load_proxy(&db).1);
    }
    #[test]
    fn skip_proxy_flag() {
        let db = mem();
        assert!(!skips_proxy(&db, 1));
        db.execute("INSERT INTO settings VALUES('noproxy.1','1')", []).unwrap();
        assert!(skips_proxy(&db, 1));
        assert!(!skips_proxy(&db, 2));
    }
    #[test]
    fn docker_check_reports_missing_and_stopped() {
        let wait = std::time::Duration::from_secs(5);
        let e = docker_check(Path::new("/nonexistent/docker"), wait).unwrap_err();
        assert!(e.contains("not installed"), "{e}");
        // `false` exits with an error, like a docker CLI whose engine is not running.
        let e = docker_check(Path::new("/usr/bin/false"), wait).unwrap_err();
        assert!(e.contains("not running"), "{e}");
        assert!(docker_check(Path::new("/usr/bin/true"), wait).is_ok());
    }
    #[test]
    fn source_deploy_only_when_there_is_no_build_script() {
        let dir = std::env::temp_dir().join(format!("server-manager-build-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let d = dir.to_str().unwrap();
        fs::write(dir.join("package.json"), r#"{"scripts":{"dev":"nodemon server.js"}}"#).unwrap();
        assert!(!has_build_script(d).unwrap());
        fs::write(dir.join("package.json"), r#"{"scripts":{"build":"vite build"}}"#).unwrap();
        assert!(has_build_script(d).unwrap());
        fs::remove_file(dir.join("package.json")).unwrap();
        assert!(has_build_script(d).is_err());
        fs::remove_dir(&dir).unwrap();
        assert!(SOURCE_DEPLOY_SKIPS.contains(&"/.env") && SOURCE_DEPLOY_SKIPS.contains(&"node_modules"));
    }
    #[test]
    fn redis_connection_strings() {
        let c = parse_redis("redis://127.0.0.1:6379").unwrap();
        assert_eq!((c.host.as_str(), c.port, c.user, c.pass), ("127.0.0.1", 6379, None, None));
        let c = parse_redis("redis://:p%40ss@localhost/2").unwrap();
        assert_eq!((c.host.as_str(), c.port, c.pass.as_deref()), ("localhost", 6379, Some("p@ss")));
        let c = parse_redis("redis://bob:x@r.example.com:6380").unwrap();
        assert_eq!((c.user.as_deref(), c.port), (Some("bob"), 6380));
        assert!(parse_redis("rediss://h").is_err() && parse_redis("http://h").is_err());
        assert!(parse_redis("redis://h:0").is_err() && parse_redis("redis://;rm:1").is_err());
        assert_eq!(mask_redis("redis://u:secret@h:1"), "redis://u:****@h:1");
        assert_eq!(mask_redis("redis://:secret@h"), "redis://:****@h");
        assert_eq!(mask_redis("redis://h:1"), "redis://h:1");
    }
    #[test]
    fn redis_replies_are_read() {
        let c = parse_redis("redis://127.0.0.1").unwrap();
        let ok = "+PONG\n$20\n# Server\nredis_version:7.0.15\nuptime_in_seconds:176400\nused_memory_human:1.20M\nconnected_clients:4\n+OK\n";
        let v = redis_verdict(ok, &c).unwrap();
        assert!(v.contains("running") && v.contains("7.0.15") && v.contains("2d 1h") && v.contains("1.20M") && v.contains("4 clients"));
        assert!(redis_verdict("SERVER_MANAGER_NO_CONNECT\n", &c).unwrap_err().contains("NOT running"));
        assert!(redis_verdict("-NOAUTH Authentication required.\n", &c).unwrap().contains("needs a password"));
        assert!(redis_verdict("-WRONGPASS invalid username-password pair\n", &c).unwrap().contains("did not accept"));
        assert!(redis_verdict("garbage", &c).is_err());
        let with_pw = parse_redis("redis://:a'b@h").unwrap();
        let script = redis_probe_script(&with_pw);
        assert!(!script.contains("a'b") && script.contains("/dev/tcp/h/6379"));
    }
    #[test]
    fn dumps_are_streamed_and_tools_run_in_docker_or_host() {
        let docker = CheckCfg::default();
        assert_eq!(mongo_tool(&docker, true, "mongodump", "--gzip").unwrap(), "docker exec -i mongo mongodump --gzip");
        let host = CheckCfg { mode: "host".into(), ..Default::default() };
        assert_eq!(mongo_tool(&host, false, "mongodump", "x").unwrap(), "mongodump x");
        let path = std::env::temp_dir().join(format!("server-manager-dump-test-{}", std::process::id()));
        let f = fs::File::create(&path).unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", "cat; echo oops >&2; exit 3"]);
        let (st, err) = run_to_file(c, None, Some("password: \"x\"\n".into()), f).unwrap();
        assert_eq!(st.code(), Some(3));
        assert!(err.contains("oops"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "password: \"x\"\n");
        fs::remove_file(&path).unwrap();
        assert_eq!(fmt_bytes(512), "512 B");
        assert_eq!(fmt_bytes(5 * 1024 * 1024), "5.0 MB");
    }
    #[test]
    fn queries_run_directly_not_through_eval() {
        assert!(is_expression("db.users.find({ a: 1 })"));
        assert!(is_expression("db.users.find({ a: 1 });\n"));
        assert!(is_expression("// note; here\ndb.users.find({ a: \"x;y\" })\n  .limit(2)"));
        assert!(is_expression("db.users.countDocuments()"));
        assert!(!is_expression("{ const c = db.users; printjson(c.find().toArray()); }"));
        assert!(!is_expression("const c = db.users"));
        assert!(!is_expression("db.a.find(); db.b.find()"));
        assert!(!is_expression("// only a comment"));
        let s = query_script("", "shop", "db.users.find({});");
        assert!(s.contains("db = db.getSiblingDB(\"shop\");"));
        assert!(s.contains("let __r = (\ndb.users.find({})\n);"));
        assert!(!s.contains("eval("));
        let s = query_script("", "shop", "{ printjson(1); }");
        assert!(s.ends_with("{ printjson(1); }\n") && !s.contains("__r"));
    }
    #[test]
    fn dump_names_are_checked_and_restore_streams_a_file() {
        assert!(valid_dump_name("20261213-203000-db_client_x128_promo.archive.gz"));
        assert!(!valid_dump_name("../a.archive.gz") && !valid_dump_name("a/b.archive.gz") && !valid_dump_name("x.tar") && !valid_dump_name(".h.archive.gz"));
        let path = std::env::temp_dir().join(format!("server-manager-restore-test-{}", std::process::id()));
        fs::write(&path, "dumpdata").unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", "cat; echo hi >&2"]);
        let out = run_from_file(c, None, fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "dumpdata");
        assert!(String::from_utf8_lossy(&out.stderr).contains("hi"));
        fs::remove_file(&path).unwrap();
    }
    #[test]
    fn error_lines_pick_the_failures() {
        let text = "Restoring...\nA.cs(1,2): error CS1002: ; expected [x.csproj]\nA.cs(1,2): error CS1002: ; expected [x.csproj]\nBuild FAILED.\n";
        assert_eq!(
            error_lines(text, 5),
            "A.cs(1,2): error CS1002: ; expected [x.csproj]\nBuild FAILED."
        );
        assert_eq!(error_lines("a\nb\nc", 2), "b\nc");
    }
}
