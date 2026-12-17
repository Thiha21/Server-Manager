use crate::{err, Result};
use rusqlite::Connection;
use std::collections::HashMap;

const KEYCHAIN_SERVICE: &str = "local.servermanager.desktop";

// Imported profiles can keep using existing Keychain entries without exporting secrets.
pub(crate) static IMPORTED_ACCOUNTS: std::sync::OnceLock<HashMap<String, String>> =
    std::sync::OnceLock::new();

pub(crate) fn credential(account: &str) -> keyring::Result<keyring::Entry> {
    let service = IMPORTED_ACCOUNTS
        .get()
        .and_then(|m| m.get(account))
        .map(String::as_str)
        .unwrap_or(KEYCHAIN_SERVICE);
    keyring::Entry::new(service, account)
}

pub(crate) fn entry(id: i64) -> Result<keyring::Entry> {
    credential(&format!("server-{id}")).map_err(err)
}

pub(crate) fn forget_password(db: &Connection, id: i64) -> Result<()> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(err(e)),
    }
    db.execute("DELETE FROM settings WHERE key=?", [format!("pw.{id}")])
        .map_err(err)?;
    Ok(())
}
