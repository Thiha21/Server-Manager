use crate::servers::kind_of;
use crate::ssh::{ssh_login, Target};
use crate::storage::Store;
use crate::{err, Result};
use rusqlite::Connection;
use serde::Deserialize;

#[derive(Default, Deserialize)]
pub(crate) struct DeployCfg {
    #[serde(default)]
    pub(crate) manager: String,
    #[serde(default)]
    pub(crate) project: String,
    #[serde(default)]
    pub(crate) runtime: String,
    #[serde(default)]
    pub(crate) standalone: bool,
    #[serde(default)]
    pub(crate) settings: String,
    pub(crate) remote: String,
    pub(crate) outdir: String,
    #[serde(default)]
    pub(crate) pm2: String,
    #[serde(default)]
    pub(crate) restart: String,
    #[serde(default)]
    pub(crate) envpath: String,
    /// Paths rsync must skip, one per line, relative to the build folder.
    #[serde(default)]
    pub(crate) exclude: String,
    /// Folder on this computer where "Back up now" saves copies of the remote folder.
    #[serde(default)]
    pub(crate) backup: String,
}

/// Turns the multi-line ignore list into rsync `--exclude=` arguments.
pub(crate) fn exclude_args(text: &str) -> Result<Vec<String>> {
    let mut out = vec![];
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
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

pub(crate) fn load_cfg(db: &Connection, id: i64, service: &str) -> Result<DeployCfg> {
    let raw: String = db
        .query_row(
            "SELECT value FROM settings WHERE key=?",
            [format!("deploy.{id}.{service}")],
            |r| r.get(0),
        )
        .map_err(|_| "Save the deploy settings first.".to_owned())?;
    serde_json::from_str(&raw).map_err(err)
}

pub(crate) fn safe_path(s: &str, absolute: bool) -> bool {
    !s.is_empty()
        && s.starts_with('/') == absolute
        && s != "/"
        && !s.split('/').any(|p| p == "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}

pub(crate) fn env_target(
    store: &Store,
    id: i64,
    service: &str,
) -> Result<(Target, Option<String>, DeployCfg)> {
    let db = store.db()?;
    let kind = kind_of(&db, id, service).unwrap_or_default();
    if !["backend", "dotnet", "xray"].contains(&kind.as_str()) {
        return Err("The .env editor is available for API and Xray services only.".into());
    }
    let (t, p) = ssh_login(&db, id)?;
    Ok((t, p, load_cfg(&db, id, service)?))
}
