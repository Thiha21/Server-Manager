use crate::deployment::config::{exclude_args, load_cfg, safe_path};
use crate::deployment::dotnet::publish;
use crate::deployment::node::{
    build_service, has_build_script, restart_command, SOURCE_DEPLOY_SKIPS,
};
use crate::deployment::services::process_command;
use crate::process::{run_cmd, tail};
use crate::progress::step;
use crate::servers::{kind_of, svc_label};
use crate::ssh::{ssh_login, ssh_mux_opts, ssh_run};
use crate::storage::Store;
use crate::{err, Result};
use rusqlite::params;
use std::fs;
use std::process::Command;
use tauri::State;

/// Keep the server configuration on both .NET deployment and restore.
pub(crate) const DOTNET_SKIPS: [&str; 3] = [
    "--exclude=appsettings*.json*",
    "--exclude=.env",
    "--exclude=.env.*",
];

#[tauri::command]
pub(crate) async fn deploy_service(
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
        if kind == "ui" {
            String::new()
        } else {
            cfg.pm2.trim().to_string()
        },
    );
    // Only Node projects without a build script upload their source folder.
    let net = kind == "dotnet";
    let source_mode = !net && !has_build_script(&folder)?;
    let command = if kind == "ui" {
        restart_command("", &cfg.restart)
    } else {
        process_command(&cfg, "restart", false)?
    };
    if !safe_path(&remote, true)
        || (net && !remote.split('/').any(|s| !s.is_empty() && s != "."))
        || (!source_mode && !net && !safe_path(&outdir, false))
        || (kind != "ui" && pm2.is_empty())
        || !pm2
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
    {
        return Err("Deploy settings are invalid: use an absolute remote folder (letters, digits . _ - /), a relative build folder and a service name.".into());
    }
    let mut excludes: Vec<String> = if source_mode {
        SOURCE_DEPLOY_SKIPS
            .iter()
            .map(|p| format!("--exclude={p}"))
            .collect()
    } else {
        vec![]
    };
    if net {
        excludes.extend(DOTNET_SKIPS.map(String::from));
    }
    excludes.extend(exclude_args(&cfg.exclude)?);
    let mut restarted = false;
    let result: Result<()> = async {
        let root = fs::canonicalize(&folder).map_err(err)?;
        let published;
        let out = if net {
            step(&app, "deploy", 1, 3, "Publishing .NET Release");
            published = publish(
                folder.clone(),
                cfg.project.clone(),
                cfg.runtime.clone(),
                cfg.standalone,
            )
            .await?;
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
        let dest = if source_mode || net {
            remote.clone()
        } else {
            format!("{remote}/{outdir}")
        };
        let (t, pw, d) = (target.clone(), ssh_pw.clone(), dest.clone());
        let mk = tauri::async_runtime::spawn_blocking(move || {
            ssh_run(&t, &format!("mkdir -p {d}"), pw.as_deref(), None)
        })
        .await
        .map_err(err)?
        .map_err(err)?;
        if !mk.status.success() {
            return Err(format!(
                "Could not create {dest}. {}",
                String::from_utf8_lossy(&mk.stderr).trim()
            ));
        }
        let (t, pw, d) = (target.clone(), ssh_pw.clone(), dest.clone());
        let up = tauri::async_runtime::spawn_blocking(move || {
            let mut c = Command::new("rsync");
            c.args(["-rltz", "--human-readable", "--stats", "-e"])
                .arg(format!(
                    "ssh {}",
                    ssh_mux_opts(pw.is_some(), &t)
                        .iter()
                        .map(|o| if o.contains(' ') {
                            format!("'{o}'")
                        } else {
                            o.clone()
                        })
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
            return Err(format!(
                "Upload failed.\n{}",
                tail(String::from_utf8_lossy(&up.stderr).trim(), 6)
            ));
        }
        // Static sites may omit the reload command.
        let restart = if kind == "ui" {
            cfg.restart.clone()
        } else {
            String::new()
        };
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
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&rs.stderr),
                String::from_utf8_lossy(&rs.stdout)
            );
            return Err(format!("Restart failed.\n{}", tail(text.trim(), 6)));
        }
        restarted = true;
        Ok(())
    }
    .await;
    let _ = store.db()?.execute(
        "INSERT INTO activity(server,message) VALUES(?,?)",
        params![
            id,
            format!(
                "deploy {} · {}",
                svc_label(&store.db()?, id, &service),
                if result.is_ok() { "ok" } else { "failed" }
            )
        ],
    );
    result?;
    Ok(format!(
        "✔ Deployed to {target}:{}{}{}",
        if source_mode || net {
            remote.clone()
        } else {
            format!("{remote}/{outdir}")
        },
        if source_mode {
            "\n  No build script: uploaded the source folder (not node_modules, .git, .env, log)"
        } else {
            ""
        },
        if restarted {
            "\n  Service restarted"
        } else {
            ""
        }
    ))
}
