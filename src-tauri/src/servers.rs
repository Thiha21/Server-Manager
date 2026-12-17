use crate::credentials::{entry, forget_password};
use crate::database::mongo::forget_mongo;
use crate::database::redis::forget_redis;
use crate::proxy::skips_proxy;
use crate::ssh::{check_key, ssh_field};
use crate::storage::Store;
use crate::{err, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Serialize, Deserialize)]
pub(crate) struct Server {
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

pub(crate) const BUILTIN: [&str; 7] = [
    "mongo", "postgres", "redis", "backend", "dotnet", "xray", "ui",
];

/// A named instance of a built-in service type or a display-only entry.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Custom {
    #[serde(default)]
    pub(crate) key: String,
    pub(crate) name: String,
    pub(crate) kind: String,
}

pub(crate) fn load_custom(db: &Connection, id: i64) -> Vec<Custom> {
    db.query_row(
        "SELECT value FROM settings WHERE key=?",
        [format!("custom.{id}")],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|v| serde_json::from_str(&v).ok())
    .unwrap_or_default()
}

/// Resolve a built-in name or a per-server custom key to its service type.
pub(crate) fn kind_of(db: &Connection, id: i64, service: &str) -> Option<String> {
    if BUILTIN.contains(&service) {
        return Some(service.to_string());
    }
    load_custom(db, id)
        .into_iter()
        .find(|c| c.key == service)
        .map(|c| c.kind)
}

pub(crate) fn validate_custom(list: &[Custom]) -> Result<()> {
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
pub(crate) fn store_custom(db: &Connection, id: i64, new: Vec<Custom>) -> Result<()> {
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
        out.push(Custom {
            key,
            name: c.name.trim().to_string(),
            kind: c.kind,
        });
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
            params![
                format!("custom.{id}"),
                serde_json::to_string(&out).map_err(err)?
            ],
        )
        .map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn servers(store: State<Store>) -> Result<Vec<Server>> {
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

#[tauri::command]
pub(crate) fn save_server(
    store: State<Store>,
    server: Server,
    password: Option<String>,
) -> Result<i64> {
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
            + server.custom.iter().filter(|c| c.kind == kind).count()
            > 1
        {
            return Err(format!(
                "Only one {kind} connection is supported per server."
            ));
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
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,'1')",
            [format!("noproxy.{id}")],
        )
        .map_err(err)?;
    } else {
        db.execute(
            "DELETE FROM settings WHERE key=?",
            [format!("noproxy.{id}")],
        )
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
pub(crate) fn clear_password(store: State<Store>, id: i64) -> Result<()> {
    forget_password(&store.db()?, id)
}

#[tauri::command]
pub(crate) fn delete_server(store: State<Store>, id: i64) -> Result<()> {
    let db = store.db()?;
    forget_password(&db, id)?;
    forget_mongo(&db, id)?;
    forget_redis(&db, id)?;
    db.execute(
        "DELETE FROM settings WHERE key LIKE ?",
        [format!("postgres.{id}.%")],
    )
    .map_err(err)?;
    db.execute(
        "DELETE FROM settings WHERE key LIKE ?",
        [format!("deploy.{id}.%")],
    )
    .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key=?", [format!("key.{id}")])
        .map_err(err)?;
    db.execute(
        "DELETE FROM settings WHERE key=?",
        [format!("noproxy.{id}")],
    )
    .map_err(err)?;
    db.execute(
        "DELETE FROM settings WHERE key LIKE ?",
        [format!("check.{id}.%")],
    )
    .map_err(err)?;
    db.execute(
        "DELETE FROM settings WHERE key LIKE ?",
        [format!("source.{id}.%")],
    )
    .map_err(err)?;
    db.execute("DELETE FROM settings WHERE key=?", [format!("custom.{id}")])
        .map_err(err)?;
    db.execute("DELETE FROM activity WHERE server=?", [id])
        .map_err(err)?;
    db.execute("DELETE FROM servers WHERE id=?", [id])
        .map_err(err)?;
    Ok(())
}

/// Display name of a service: the custom name, or the key for built-ins.
pub(crate) fn svc_label(db: &Connection, id: i64, service: &str) -> String {
    load_custom(db, id)
        .into_iter()
        .find(|c| c.key == service)
        .map_or(service.to_string(), |c| c.name)
}
