use crate::deployment::config::{env_target, DeployCfg};
use crate::deployment::node::login_shell;
use crate::ssh::ssh_run;
use crate::storage::{log_activity, Store};
use crate::{err, Result};
use tauri::State;

pub(crate) fn process_command(cfg: &DeployCfg, action: &str, update: bool) -> Result<String> {
    let name = cfg.pm2.trim();
    if name.is_empty()
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
        || !matches!(action, "start" | "stop" | "restart" | "status" | "logs")
    {
        return Err("Check the service name and action.".into());
    }
    match cfg.manager.as_str() {
        "systemd" => {
            let unit = if name.ends_with(".service") {
                name.to_owned()
            } else {
                format!("{name}.service")
            };
            Ok(match action {
                "logs" => format!("journalctl --no-pager -n 80 -u {unit}"),
                "status" => format!("systemctl --no-pager status {unit}"),
                _ => format!("systemctl --no-ask-password {action} {unit}"),
            })
        }
        "" | "pm2" => {
            if name.eq_ignore_ascii_case("all") {
                return Err("Specify a single PM2 process.".into());
            }
            Ok(login_shell(&match action {
                "logs" => format!("pm2 logs {name} --nostream --lines 80"),
                "status" => format!("pm2 describe {name}"),
                "restart" if update => format!("pm2 restart {name} --update-env"),
                _ => format!("pm2 {action} {name}"),
            }))
        }
        _ => Err("Choose PM2 or systemd.".into()),
    }
}

#[tauri::command]
pub(crate) async fn process_action(
    store: State<'_, Store>,
    id: i64,
    service: String,
    action: String,
) -> Result<String> {
    let (t, p, cfg) = env_target(&store, id, &service)?;
    let cmd = process_command(&cfg, &action, false)?;
    let out = tauri::async_runtime::spawn_blocking(move || ssh_run(&t, &cmd, p.as_deref(), None))
        .await
        .map_err(err)?
        .map_err(err)?;
    let ok = out.status.success();
    log_activity(
        &store,
        id,
        format!(
            "{service} · {action} · {}",
            if ok { "ok" } else { "failed" }
        ),
    );
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !ok {
        return Err(format!("{action} failed. {output}"));
    }
    Ok(if output.is_empty() {
        format!("{action} completed")
    } else {
        output
    })
}
