use crate::storage::Store;
use crate::{err, Result};
use rusqlite::Connection;
use serde::Serialize;
use tauri::State;

/// True when this server is set to connect directly, whatever the proxy switch says.
pub(crate) fn skips_proxy(db: &Connection, id: i64) -> bool {
    db.query_row(
        "SELECT 1 FROM settings WHERE key=?",
        [format!("noproxy.{id}")],
        |_| Ok(()),
    )
    .is_ok()
}

const DEFAULT_PROXY: &str = "127.0.0.1:2080";

/// Global proxy settings (one for every server): `(address, on)`.
pub(crate) fn load_proxy(db: &Connection) -> (String, bool) {
    // The proxy is a Mac feature (it needs `nc`); on Windows the VPN's own
    // app allow-list does this job, so the setting is always off there.
    if cfg!(windows) {
        return (DEFAULT_PROXY.to_string(), false);
    }
    db.query_row(
        "SELECT value FROM settings WHERE key='proxy.global'",
        [],
        |r| r.get::<_, String>(0),
    )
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

pub(crate) fn store_proxy(db: &Connection, addr: &str, on: bool) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO settings VALUES('proxy.global',?)",
        [serde_json::json!({"addr": addr, "on": on}).to_string()],
    )
    .map_err(err)?;
    Ok(())
}

/// Accepts `host:port` (an optional `socks5://` prefix is dropped) and returns it cleaned.
pub(crate) fn clean_proxy(input: &str) -> Result<String> {
    let t = input.trim();
    let t = t.strip_prefix("socks5://").unwrap_or(t);
    let bad = || "Proxy must look like 127.0.0.1:2080 (host and port).".to_string();
    let (host, port) = t.rsplit_once(':').ok_or_else(bad)?;
    let port_ok = port.parse::<u16>().map_or(false, |p| p > 0);
    let host_ok = !host.is_empty()
        && !host.starts_with('-')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !port_ok || !host_ok {
        return Err(bad());
    }
    Ok(format!("{host}:{port}"))
}

#[derive(Serialize)]
pub(crate) struct ProxyCfg {
    addr: String,
    on: bool,
}

#[tauri::command]
pub(crate) fn proxy_get(store: State<Store>) -> Result<ProxyCfg> {
    let (addr, on) = load_proxy(&store.db()?);
    Ok(ProxyCfg { addr, on })
}

#[tauri::command]
pub(crate) fn proxy_set(store: State<Store>, addr: String, on: bool) -> Result<ProxyCfg> {
    let addr = clean_proxy(&addr)?;
    store_proxy(&store.db()?, &addr, on)?;
    Ok(ProxyCfg { addr, on })
}
