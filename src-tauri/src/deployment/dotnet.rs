use crate::builds::find_dotnet;
use crate::process::error_lines;
use crate::{err, Result};
use std::fs;
use std::process::Command;

pub(crate) async fn publish(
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
pub(crate) async fn check_publish(
    folder: String,
    project: String,
    runtime: String,
    standalone: bool,
) -> Result<String> {
    let _dir = publish(folder, project, runtime, standalone).await?;
    Ok("Release publish succeeded in a temporary folder. No files uploaded.".into())
}
