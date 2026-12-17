use crate::credentials::credential;
use crate::process::tail;
use crate::ssh::{ssh_login, ssh_run};
use crate::storage::Store;
use crate::{err, Result};
use rusqlite::{params, Connection};
use tauri::State;

/// A parsed `redis://[user]:[password]@host[:port][/db]` connection string.
#[derive(Debug, PartialEq)]
pub(crate) struct RedisConn {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) user: Option<String>,
    pub(crate) pass: Option<String>,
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

pub(crate) fn parse_redis(url: &str) -> Result<RedisConn> {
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
            p.parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or("The port must be a number from 1 to 65535.")?,
        ),
        None => (hostport, 6379),
    };
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(
            "The host may only use letters, digits . _ - (example: redis://127.0.0.1:6379).".into(),
        );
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
    Ok(RedisConn {
        host: host.into(),
        port,
        user,
        pass,
    })
}

/// The string with its password hidden, safe to show and keep in the database.
pub(crate) fn mask_redis(url: &str) -> String {
    let url = url.trim();
    let Some(rest) = url.strip_prefix("redis://") else {
        return url.into();
    };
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
pub(crate) fn redis_probe_script(c: &RedisConn) -> String {
    let mut payload = String::new();
    match (&c.user, &c.pass) {
        (Some(u), Some(p)) => payload += &resp(&["AUTH", u, p]),
        (None, Some(p)) => payload += &resp(&["AUTH", p]),
        _ => {}
    }
    for cmd in [
        vec!["PING"],
        vec!["INFO", "server"],
        vec!["INFO", "memory"],
        vec!["INFO", "clients"],
        vec!["QUIT"],
    ] {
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
pub(crate) fn redis_verdict(text: &str, c: &RedisConn) -> Result<String> {
    let at = format!("{}:{}", c.host, c.port);
    if text.contains("SERVER_MANAGER_NO_CONNECT") {
        return Err(format!(
            "Redis is NOT running: nothing is listening on {at} on the server."
        ));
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
    if text.contains("-WRONGPASS")
        || text.contains("invalid password")
        || text.contains("-ERR AUTH")
    {
        return Ok(format!("Redis is running at {at}, but it did not accept the password in the connection string."));
    }
    Err(format!(
        "Redis did not answer correctly at {at}. {}",
        tail(text.trim(), 3)
    ))
}

fn saved_redis(db: &Connection, id: i64) -> Result<Option<String>> {
    let get = |k: &str| -> Option<String> {
        db.query_row(
            "SELECT value FROM settings WHERE key=?",
            [format!("{k}.{id}")],
            |r| r.get(0),
        )
        .ok()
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

pub(crate) fn forget_redis(db: &Connection, id: i64) -> Result<()> {
    match credential(&format!("redis-{id}"))
        .map_err(err)?
        .delete_credential()
    {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    for k in ["redis.url", "redis.shown", "redis.pw"] {
        db.execute("DELETE FROM settings WHERE key=?", [format!("{k}.{id}")])
            .map_err(err)?;
    }
    Ok(())
}

/// Saves the connection string; a password in it goes to the Keychain, and
/// only a masked copy is kept in the database. Returns the text to show.
#[tauri::command]
pub(crate) fn redis_save(store: State<Store>, id: i64, url: String) -> Result<String> {
    let conn = parse_redis(&url)?;
    let db = store.db()?;
    forget_redis(&db, id)?;
    let shown = mask_redis(&url);
    let put = |k: &str, v: &str| {
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,?)",
            params![format!("{k}.{id}"), v],
        )
        .map_err(err)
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
pub(crate) fn redis_forget(store: State<Store>, id: i64) -> Result<()> {
    forget_redis(&store.db()?, id)
}

/// Is Redis answering? Runs the probe on the server over SSH; `url` is what
/// is typed in the box (None = the saved one, or 127.0.0.1:6379).
#[tauri::command]
pub(crate) async fn redis_check(
    store: State<'_, Store>,
    id: i64,
    url: Option<String>,
) -> Result<String> {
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
        ssh_run(
            &target,
            "timeout 12 bash -s",
            ssh_pw.as_deref(),
            Some(script),
        )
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
