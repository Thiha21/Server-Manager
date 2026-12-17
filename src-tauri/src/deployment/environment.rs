use crate::deployment::config::{env_target, safe_path, DeployCfg};
use crate::deployment::services::process_command;
use crate::process::{quote, tail};
use crate::servers::{kind_of, svc_label};
use crate::ssh::ssh_run;
use crate::storage::{log_activity, Store};
use crate::{err, Result};
use tauri::State;

/// Restart command after a `.env` change: pm2, with fresh env vars.
pub(crate) fn env_restart_command(cfg: &DeployCfg) -> Result<String> {
    process_command(cfg, "restart", true)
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
            return Err(format!(
                "Line {} is not KEY=value, a comment or blank.",
                i + 1
            ));
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn env_read(store: State<'_, Store>, id: i64, service: String) -> Result<String> {
    let (target, pw, cfg) = env_target(&store, id, &service)?;
    let json = kind_of(&store.db()?, id, &service).as_deref() == Some("dotnet");
    let path = if json {
        json_path(&cfg)?
    } else {
        env_path(&cfg)?
    };
    let out = tauri::async_runtime::spawn_blocking(move || {
        ssh_run(
            &target,
            &format!("head -c 200001 {path}"),
            pw.as_deref(),
            None,
        )
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    if !out.status.success() {
        return Err(format!(
            "Could not read the file. {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    if out.stdout.len() > 200_000 {
        return Err("The file is larger than 200 KB; edit it on the server instead.".into());
    }
    log_activity(
        &store,
        id,
        format!(
            "{} · configuration loaded",
            store
                .db()
                .map_or(service.clone(), |d| svc_label(&d, id, &service))
        ),
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[tauri::command]
pub(crate) async fn env_write(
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
    let json = kind_of(&store.db()?, id, &service).as_deref() == Some("dotnet");
    let path = if json {
        json_path(&cfg)?
    } else {
        env_path(&cfg)?
    };
    if json {
        validate_json(&content)?;
    } else {
        env_valid(&content)?;
    }
    let create_only = json && create.unwrap_or(false);
    // Validate the service before changing the file.
    let restart_cmd = if restart {
        Some(env_restart_command(&cfg)?)
    } else {
        None
    };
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
        ssh_run(
            &t,
            &format!("sh -c {}", quote(&script)),
            p.as_deref(),
            Some(content),
        )
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    if !out.status.success() {
        log_activity(
            &store,
            id,
            format!(
                "{} · configuration save failed",
                store
                    .db()
                    .map_or(service.clone(), |d| svc_label(&d, id, &service))
            ),
        );
        return Err(format!(
            "Save failed. {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut log = String::from_utf8_lossy(&out.stdout).trim().to_string();
    log_activity(
        &store,
        id,
        format!(
            "{} · configuration updated",
            store
                .db()
                .map_or(service.clone(), |d| svc_label(&d, id, &service))
        ),
    );
    if let Some(cmd) = restart_cmd {
        let rs = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&target, &cmd, pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        log.push_str("\n▶ Restart\n");
        log.push_str(&tail(&String::from_utf8_lossy(&rs.stdout), 12));
        if !rs.status.success() {
            return Err(format!(
                "{log}\n✖ Saved, but restart failed. {}",
                String::from_utf8_lossy(&rs.stderr).trim()
            ));
        }
    }
    Ok(log)
}

pub(crate) fn json_path(cfg: &DeployCfg) -> Result<String> {
    let name = cfg.settings.trim();
    let path = format!("{}/{}", cfg.remote.trim().trim_end_matches('/'), name);
    if !safe_path(cfg.remote.trim().trim_end_matches('/'), true)
        || !safe_path(&path, true)
        || name.contains('/')
        || !(name == "appsettings.json"
            || name.starts_with("appsettings.") && name.ends_with(".json"))
    {
        return Err(
            "Use appsettings.json or appsettings.Environment.json in the deployment folder.".into(),
        );
    }
    Ok(path)
}
pub(crate) fn validate_json(text: &str) -> Result<()> {
    if text.len() > 200000 {
        return Err("File exceeds 200 KB.".into());
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(err)?;
    if !value.is_object() {
        return Err("Expected a JSON object.".into());
    }
    Ok(())
}
