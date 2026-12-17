use crate::process::error_lines;
use crate::progress::step;
use crate::{err, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[tauri::command]
pub(crate) async fn build_mac(
    folder: String,
    script: String,
    release: Option<String>,
) -> Result<String> {
    if !cfg!(target_os = "macos") {
        return Err("This build needs a Mac.".into());
    }
    let root = fs::canonicalize(folder).map_err(err)?;
    let file = fs::canonicalize(script).map_err(err)?;
    if !root.is_dir()
        || !file.is_file()
        || !file.starts_with(&root)
        || file.extension() != Some(std::ffi::OsStr::new("sh"))
    {
        return Err("Choose a shell packaging script inside the source folder.".into());
    }
    let started = std::time::SystemTime::now() - std::time::Duration::from_secs(2);
    let scan_root = root.clone();
    let output = tauri::async_runtime::spawn_blocking(move || {
        Command::new("/bin/sh").arg(file).current_dir(root).output()
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        match newest_since(&scan_root, ".dmg", started, 2) {
            Some((dmg, _)) => {
                let copied = to_release(&dmg, &release)?;
                Ok(format!("✔ Installer built\n  {}{}", dmg.display(), copied))
            }
            None => Err("The build finished but no new .dmg was found in the source folder. Check the script's output folder.".into()),
        }
    } else {
        Err(format!(
            "The packaging script failed ({}).\n{}",
            output.status,
            error_lines(&log, 8)
        ))
    }
}

pub(crate) fn find_dotnet() -> PathBuf {
    let mut dirs =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    dirs.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/share/dotnet"),
    ]);
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join(".dotnet"));
        dirs.push(home.join("Library/Application Support/dotnetup/dotnet"));
    }
    dirs.into_iter()
        .map(|d| d.join("dotnet"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("dotnet"))
}

/// Newest file with `ext` under `dir` (up to `depth` levels down) modified since `since`.
fn newest_since(
    dir: &Path,
    ext: &str,
    since: std::time::SystemTime,
    depth: u8,
) -> Option<(PathBuf, u64)> {
    let mut best: Option<(PathBuf, u64, std::time::SystemTime)> = None;
    for e in fs::read_dir(dir).ok()?.filter_map(|e| e.ok()) {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_lowercase();
        let found = if p.is_dir() {
            if depth == 0 || name.starts_with('.') || name == "node_modules" {
                None
            } else {
                newest_since(&p, ext, since, depth - 1).and_then(|(p, l)| {
                    Some((p.clone(), l, fs::metadata(&p).ok()?.modified().ok()?))
                })
            }
        } else if name.ends_with(ext) {
            let m = e.metadata().ok()?;
            let t = m.modified().ok()?;
            (t >= since).then(|| (p, m.len(), t))
        } else {
            None
        };
        if let Some(f) = found {
            if best.as_ref().map_or(true, |b| f.2 > b.2) {
                best = Some(f);
            }
        }
    }
    best.map(|(p, l, _)| (p, l))
}

/// Copies a finished build into the shared release folder, if one is set.
fn to_release(src: &Path, release: &Option<String>) -> Result<String> {
    let Some(dir) = release.as_deref().filter(|d| !d.trim().is_empty()) else {
        return Ok(String::new());
    };
    let dir =
        fs::canonicalize(dir).map_err(|_| "The release folder no longer exists.".to_owned())?;
    if !dir.is_dir() {
        return Err("The release folder is not a folder.".into());
    }
    let name = src.file_name().ok_or("Bad file name.")?;
    let dest = dir.join(name);
    fs::copy(src, &dest).map_err(err)?;
    Ok(format!(
        "\n✔ Copied to release folder:\n  {}",
        dest.display()
    ))
}

fn find_docker() -> PathBuf {
    [
        "/usr/local/bin/docker",
        "/opt/homebrew/bin/docker",
        "/Applications/Docker.app/Contents/Resources/bin/docker",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.exists())
    .unwrap_or_else(|| PathBuf::from("docker"))
}

/// Checks that Docker is installed and its engine is running.
pub(crate) fn docker_check(bin: &Path, wait: std::time::Duration) -> Result<()> {
    let mut child = match Command::new(bin)
        .args(["info", "--format", "{{.ServerVersion}}"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("Docker is not installed. Install Docker Desktop, start it, then click Build EXE again.".into())
        }
        Err(e) => return Err(format!("Could not run Docker: {e}")),
    };
    let start = std::time::Instant::now();
    loop {
        match child.try_wait().map_err(err)? {
            Some(st) if st.success() => return Ok(()),
            Some(_) => {
                return Err("Docker is not running. Start Docker Desktop, wait until it says it is running, then click Build EXE again.".into())
            }
            None if start.elapsed() > wait => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Docker is not responding. Wait for Docker Desktop to finish starting, then click Build EXE again.".into());
            }
            None => std::thread::sleep(std::time::Duration::from_millis(150)),
        }
    }
}

fn find_iss(root: &Path) -> Option<PathBuf> {
    let mut found = None;
    for depth1 in fs::read_dir(root).ok()?.filter_map(|e| e.ok()) {
        let p = depth1.path();
        let name = depth1.file_name().to_string_lossy().into_owned();
        if p.is_file() && name.ends_with(".iss") {
            return Some(p);
        }
        if p.is_dir()
            && !name.starts_with('.')
            && !["bin", "obj", "publish", "node_modules", "releases"].contains(&name.as_str())
        {
            if let Ok(rd) = fs::read_dir(&p) {
                for f in rd.filter_map(|e| e.ok()) {
                    if f.file_name().to_string_lossy().ends_with(".iss") && found.is_none() {
                        found = Some(f.path());
                    }
                }
            }
        }
    }
    found
}

/// Publishes the Windows app to a temporary folder, wraps it in a single
/// Setup .exe with Inno Setup (Wine in Docker), then removes the temporary folder.
#[tauri::command]
pub(crate) async fn build_windows_installer(
    app: tauri::AppHandle,
    folder: String,
    project: String,
    release: Option<String>,
) -> Result<String> {
    let root = fs::canonicalize(folder).map_err(err)?;
    let proj = fs::canonicalize(project).map_err(err)?;
    if !root.is_dir()
        || !proj.is_file()
        || !proj.starts_with(&root)
        || proj.extension() != Some(std::ffi::OsStr::new("csproj"))
    {
        return Err("Choose a .csproj project file inside the source folder.".into());
    }
    let iss = find_iss(&root).ok_or("No Inno Setup script (.iss) found in the source folder.")?;
    let report_root = root.clone();

    let started = std::time::SystemTime::now() - std::time::Duration::from_secs(2);
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        // Fail fast, before the long publish step, if Docker is not up.
        docker_check(&find_docker(), std::time::Duration::from_secs(20))?;
        let staging = tempfile::Builder::new()
            .prefix(".server-manager-stage-")
            .tempdir_in(&root)
            .map_err(err)?;
        let stage = staging.path();
        step(&app, "win", 1, 3, "Publishing the app");
        let r = (|| -> Result<()> {
            let out = Command::new(find_dotnet())
                .arg("publish")
                .arg(&proj)
                .args(["-c", "Release", "-r", "win-x64", "--self-contained", "true"])
                .arg("-p:EnableWindowsTargeting=true")
                .arg("-o")
                .arg(&stage)
                .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
                .current_dir(&root)
                .output()
                .map_err(|e| format!("Could not run dotnet (is the .NET SDK installed?): {e}"))?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !out.status.success() {
                return Err(format!("Publish failed.\n{}", error_lines(&text, 6)));
            }
            step(&app, "win", 2, 3, "Checking published executable");
            if !fs::read_dir(&stage).map_err(err)?.flatten().any(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            }) {
                return Err("The published project did not produce a Windows executable.".into());
            }
            step(&app, "win", 3, 3, "Building the installer");
            let iss_dir = iss.parent().unwrap_or(&root);
            let depth = iss_dir
                .strip_prefix(&root)
                .map_or(0, |p| p.components().count());
            let src = format!(
                "{}{}",
                "..\\".repeat(depth),
                stage.file_name().unwrap().to_string_lossy()
            );
            let rel = iss
                .strip_prefix(&root)
                .map_err(err)?
                .to_string_lossy()
                .replace('\\', "/");
            let out = Command::new(find_docker())
                .args(["run", "--rm", "--platform", "linux/amd64", "-v"])
                .arg(format!("{}:/work", root.display()))
                .arg("amake/innosetup")
                .arg(format!("/DPublishSource={src}"))
                .arg(rel)
                .output()
                .map_err(|e| format!("Could not run Docker: {e}"))?;
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !out.status.success() {
                return Err(format!(
                    "Installer build failed.\n{}",
                    error_lines(&text, 6)
                ));
            }
            Ok(())
        })();

        r
    })
    .await
    .map_err(err)??;
    // the installer script writes into <source folder>/releases
    Ok(match newest_since(&report_root.join("releases"), ".exe", started, 0) {
        Some((path, len)) => {
            let copied = to_release(&path, &release)?;
            format!(
                "✔ Installer built ({:.1} MB)\n  {}{}",
                len as f64 / 1_048_576.0,
                path.display(),
                copied
            )
        }
        None => return Err("The build finished but no new .exe was found in the releases folder. Check the installer script's output folder.".into()),
    })
}
