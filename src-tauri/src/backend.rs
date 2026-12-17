use super::*;

pub(super) fn process_command(cfg: &DeployCfg, action: &str, update: bool) -> Result<String> {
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
pub(super) async fn process_action(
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

pub(super) async fn publish(
    folder: String,
    project: String,
    runtime: String,
    standalone: bool,
) -> Result<tempfile::TempDir> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = fs::canonicalize(folder).map_err(err)?;
        let file = fs::canonicalize(root.join(project.trim()))
            .map_err(|_| "Choose a valid .csproj inside the source folder.".to_owned())?;
        if !file.starts_with(&root)
            || !file.is_file()
            || file.extension().and_then(|x| x.to_str()) != Some("csproj")
            || !matches!(
                runtime.as_str(),
                "linux-x64" | "linux-arm64" | "linux-musl-x64" | "linux-musl-arm64"
            )
        {
            return Err("Check the project file and Linux runtime.".into());
        }
        let dir = tempfile::tempdir().map_err(err)?;
        let out = Command::new(find_dotnet())
            .current_dir(root)
            .arg("publish")
            .arg(file)
            .args([
                "-c",
                "Release",
                "-r",
                &runtime,
                "--self-contained",
                if standalone { "true" } else { "false" },
                "-o",
            ])
            .arg(dir.path())
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .output()
            .map_err(|e| format!("Check the .NET SDK installation. {e}"))?;
        if !out.status.success() {
            return Err(error_lines(
                &format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                ),
                12,
            ));
        }
        if !fs::read_dir(dir.path()).map_err(err)?.flatten().any(|f| {
            f.file_name()
                .to_string_lossy()
                .ends_with(".runtimeconfig.json")
        }) {
            return Err("No runtime configuration found. Select an executable API project.".into());
        }
        Ok(dir)
    })
    .await
    .map_err(err)?
}
#[tauri::command]
pub(super) async fn check_publish(
    folder: String,
    project: String,
    runtime: String,
    standalone: bool,
) -> Result<String> {
    let _dir = publish(folder, project, runtime, standalone).await?;
    Ok("Release publish succeeded in a temporary folder. No files uploaded.".into())
}

pub(super) fn json_path(cfg: &DeployCfg) -> Result<String> {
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
pub(super) fn validate_json(text: &str) -> Result<()> {
    if text.len() > 200000 {
        return Err("File exceeds 200 KB.".into());
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(err)?;
    if !value.is_object() {
        return Err("Expected a JSON object.".into());
    }
    Ok(())
}
#[test]
fn managers_and_settings() {
    let mut cfg: DeployCfg =
        serde_json::from_str(r#"{"remote":"/opt/api","outdir":"","pm2":"api"}"#).unwrap();
    assert!(process_command(&cfg, "restart", false)
        .unwrap()
        .contains("pm2 restart api"));
    cfg.manager = "systemd".into();
    assert_eq!(
        process_command(&cfg, "restart", true).unwrap(),
        "systemctl --no-ask-password restart api.service"
    );
    cfg.pm2 = "api.service".into();
    assert!(process_command(&cfg, "logs", false)
        .unwrap()
        .ends_with(" api.service"));
    cfg.pm2 = "--all".into();
    assert!(process_command(&cfg, "stop", false).is_err());
    cfg.settings = "appsettings.Production.json".into();
    assert_eq!(
        json_path(&cfg).unwrap(),
        "/opt/api/appsettings.Production.json"
    );
    cfg.settings = "appsettings../other.json".into();
    assert!(json_path(&cfg).is_err());
    assert!(validate_json("{}").is_ok());
    assert!(validate_json("[1]").is_err());
    assert!(validate_json("{").is_err());
}
#[test]
#[ignore = "requires .NET 10 SDK and Linux runtime pack"]
fn publish_smoke() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("Api.csproj"),r#"<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#).unwrap();
    fs::write(root.path().join("Program.cs"),"var app = Microsoft.AspNetCore.Builder.WebApplication.CreateBuilder(args).Build(); app.Run();").unwrap();
    let dir = tauri::async_runtime::block_on(publish(
        root.path().display().to_string(),
        "Api.csproj".into(),
        "linux-x64".into(),
        false,
    ))
    .unwrap();
    assert!(dir.path().join("Api.dll").is_file());
}
