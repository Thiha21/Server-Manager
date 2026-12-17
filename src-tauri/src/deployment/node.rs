use crate::process::{error_lines, quote};
use crate::{err, Result};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[tauri::command]
pub(crate) async fn build_service(folder: String) -> Result<String> {
    let dir = fs::canonicalize(folder).map_err(err)?;
    let manifest = fs::read(dir.join("package.json"))
        .map_err(|_| "Choose a folder containing package.json".to_owned())?;
    let package: serde_json::Value = serde_json::from_slice(&manifest).map_err(err)?;
    if package
        .pointer("/scripts/build")
        .and_then(|v| v.as_str())
        .is_none()
    {
        return Err("This package has no build script.".into());
    }
    let out = tauri::async_runtime::spawn_blocking(move || {
        let npm = if cfg!(target_os = "windows") {
            "npm.cmd"
        } else {
            "npm"
        };
        let mut paths = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        if cfg!(target_os = "macos") {
            paths.extend([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ])
        }
        Command::new(npm)
            .args(["run", "build"])
            .env(
                "PATH",
                std::env::join_paths(paths).map_err(std::io::Error::other)?,
            )
            .current_dir(dir)
            .output()
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(String::new())
    } else {
        Err(format!("Build failed.\n{}", error_lines(&text, 8)))
    }
}

/// SSH starts a bare shell, so tools installed through nvm (pm2, node) are often
/// missing from PATH. Load nvm if present and append the usual install folders
/// (appended, so the server's own PATH still wins).
const NODE_PATH_SETUP: &str = r#"export NVM_DIR="${NVM_DIR:-$HOME/.nvm}"; [ -s "$NVM_DIR/nvm.sh" ] && . "$NVM_DIR/nvm.sh" >/dev/null 2>&1; for d in "$NVM_DIR"/versions/node/*/bin "$HOME/.npm-global/bin" "$HOME/.local/share/pnpm" "$HOME/.yarn/bin" /usr/local/bin /usr/local/lib/node_modules/.bin /usr/lib/node_modules/.bin; do [ -d "$d" ] && PATH="$PATH:$d"; done; "#;

pub(crate) fn login_shell(cmd: &str) -> String {
    format!("bash -lc {}", quote(&format!("{NODE_PATH_SETUP}{cmd}")))
}

pub(crate) fn restart_command(pm2: &str, restart: &str) -> String {
    if restart.trim().is_empty() {
        login_shell(&format!("pm2 restart {pm2}"))
    } else {
        login_shell(restart.trim())
    }
}

/// Does this package.json define a `build` script?
pub(crate) fn has_build_script(folder: &str) -> Result<bool> {
    let dir = fs::canonicalize(folder).map_err(err)?;
    let manifest = fs::read(dir.join("package.json"))
        .map_err(|_| "Choose a folder containing package.json".to_owned())?;
    let package: serde_json::Value = serde_json::from_slice(&manifest).map_err(err)?;
    Ok(package
        .pointer("/scripts/build")
        .and_then(|v| v.as_str())
        .is_some())
}

/// Exclude local dependencies and server-specific data from source uploads.
pub(crate) const SOURCE_DEPLOY_SKIPS: [&str; 5] =
    ["node_modules", ".git", "/.env", "/log", ".DS_Store"];
