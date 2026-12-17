use crate::deployment::config::DeployCfg;
use crate::deployment::dotnet::publish;
use crate::deployment::environment::{json_path, validate_json};
use crate::deployment::services::process_command;
use std::fs;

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
