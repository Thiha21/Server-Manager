use crate::{err, Result};
use rusqlite::{params, Connection};
use std::path::PathBuf;
use tauri::State;

pub(crate) struct Store(pub(crate) PathBuf);

impl Store {
    pub(crate) fn db(&self) -> Result<Connection> {
        Connection::open(&self.0).map_err(err)
    }
}

pub(crate) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch("BEGIN; CREATE TABLE IF NOT EXISTS servers(id INTEGER PRIMARY KEY,name TEXT NOT NULL COLLATE NOCASE UNIQUE,region TEXT NOT NULL,host TEXT NOT NULL,login TEXT NOT NULL,services TEXT NOT NULL);CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);CREATE TABLE IF NOT EXISTS activity(id INTEGER PRIMARY KEY,server INTEGER,message TEXT NOT NULL,ts INTEGER NOT NULL DEFAULT(unixepoch())); COMMIT;").map_err(err)
}

#[tauri::command]
pub(crate) fn setting(store: State<Store>, key: String) -> Result<String> {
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
pub(crate) fn save_setting(store: State<Store>, key: String, value: String) -> Result<()> {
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
pub(crate) fn history(store: State<Store>, id: i64) -> Result<Vec<(i64, String)>> {
    let db = store.db()?;
    let mut q = db
        .prepare("SELECT ts,message FROM activity WHERE server=? ORDER BY id DESC LIMIT 10")
        .map_err(err)?;
    let rows = q
        .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}

pub(crate) fn log_activity(store: &Store, id: i64, msg: String) {
    if let Ok(db) = store.db() {
        let _ = db.execute(
            "INSERT INTO activity(server,message) VALUES(?,?)",
            params![id, msg],
        );
    }
}
