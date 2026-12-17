use crate::credentials::credential;
use crate::ssh::{ssh_field, ssh_login, ssh_run, Target};
use crate::storage::Store;
use crate::{err, Result};
use rusqlite::{params, Connection};
use serde::Deserialize;
use tauri::State;

/// Per-server MongoDB connection settings (key `check.<id>.mongo`; older
/// entries may carry unused health-check fields, which are ignored).
#[derive(Deserialize, Default)]
pub(crate) struct CheckCfg {
    /// MongoDB only: "docker" (default) or "host".
    #[serde(default)]
    pub(crate) mode: String,
    /// MongoDB only: Docker container name.
    #[serde(default)]
    pub(crate) container: String,
}

pub(crate) fn check_cfg(db: &Connection, id: i64, service: &str) -> CheckCfg {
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
pub(crate) fn mongo_tool(
    cfg: &CheckCfg,
    interactive: bool,
    tool: &str,
    args: &str,
) -> Result<String> {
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
    Ok(format!(
        "docker exec {}{name} {tool} {args}",
        if interactive { "-i " } else { "" }
    ))
}

pub(crate) fn mongo_shell(cfg: &CheckCfg, interactive: bool, args: &str) -> Result<String> {
    mongo_tool(cfg, interactive, "mongosh", args)
}

const WRITE_WORDS: [&str; 16] = [
    "insert",
    "update",
    "delete",
    "remove",
    "drop",
    "replace",
    "bulkwrite",
    "createcollection",
    "createindex",
    "rename",
    "save(",
    "findandmodify",
    "$out",
    "$merge",
    "runcommand",
    "admincommand",
];

fn looks_like_write(q: &str) -> bool {
    let q = q.to_lowercase();
    WRITE_WORDS.iter().any(|w| q.contains(w))
}

pub(crate) fn mongo_password(
    db: &Connection,
    id: i64,
    typed: Option<String>,
) -> Result<Option<String>> {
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

pub(crate) fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn mongo_preamble(user: &str, pass: &Option<String>, authdb: &str) -> Result<String> {
    if user.is_empty() {
        return Ok(String::new());
    }
    let pass = pass.as_deref().ok_or("Enter the MongoDB password.")?;
    let authdb = if authdb.trim().is_empty() {
        "admin"
    } else {
        authdb.trim()
    };
    Ok(format!(
        "db.getSiblingDB({}).auth({}, {});\n",
        js(authdb),
        js(user),
        js(pass)
    ))
}

async fn mongo_run(
    target: Target,
    ssh_pw: Option<String>,
    remote: String,
    script: String,
) -> Result<String> {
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
pub(crate) fn save_mongo(
    store: State<Store>,
    id: i64,
    user: String,
    authdb: String,
    password: Option<String>,
) -> Result<()> {
    let db = store.db()?;
    for (k, v) in [
        (format!("mongo.user.{id}"), user),
        (format!("mongo.authdb.{id}"), authdb),
    ] {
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

pub(crate) fn forget_mongo(db: &Connection, id: i64) -> Result<()> {
    match credential(&format!("mongo-{id}"))
        .map_err(err)?
        .delete_credential()
    {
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
pub(crate) fn clear_mongo_password(store: State<Store>, id: i64) -> Result<()> {
    let db = store.db()?;
    match credential(&format!("mongo-{id}"))
        .map_err(err)?
        .delete_credential()
    {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    db.execute(
        "DELETE FROM settings WHERE key=?",
        [format!("mongopw.{id}")],
    )
    .map_err(err)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn mongo_databases(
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
            mongo_shell(
                &check_cfg(&db, id, "mongo"),
                true,
                "--quiet --norc --file /dev/stdin"
            )?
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
pub(crate) fn is_expression(q: &str) -> bool {
    let code = code_skeleton(q);
    let code = code.trim().trim_end_matches(';').trim();
    if code.is_empty() || code.starts_with('{') || code.contains(';') {
        return false;
    }
    let first = code
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
        .next()
        .unwrap_or("");
    ![
        "const", "let", "var", "for", "if", "while", "do", "try", "function", "class", "switch",
        "throw", "async",
    ]
    .contains(&first)
}

/// Not `eval`: code inside `eval` skips mongosh's async handling, so `find().limit()`
/// and un-awaited `bulkWrite` fail there. Code placed directly in the script works.
pub(crate) fn query_script(pre: &str, database: &str, query: &str) -> String {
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
pub(crate) async fn mongo_query(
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
            mongo_shell(
                &check_cfg(&db, id, "mongo"),
                true,
                "--quiet --norc --file /dev/stdin"
            )?
        );
        (t, p, mongo_preamble(user.trim(), &pw, &authdb)?, remote)
    };
    let script = query_script(&pre, database.trim(), &query);
    let res = mongo_run(target, ssh_pw, remote, script).await;
    let preview: String = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect();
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
