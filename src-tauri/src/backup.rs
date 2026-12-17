use crate::Result;
use std::path::PathBuf;
use std::process::Command;

pub(crate) fn fmt_bytes(n: u64) -> String {
    let u = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1024.0 && i < u.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", u[i])
    }
}

/// Local time as 20261213-104530 (epoch seconds if `date` is unavailable).
pub(crate) fn stamp() -> String {
    Command::new("date")
        .arg("+%Y%m%d-%H%M%S")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'-'))
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
                .to_string()
        })
}

/// Folder-name safe version of a label.
pub(crate) fn slug(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let t = t.trim_matches('-').to_string();
    if t.is_empty() {
        "server".into()
    } else {
        t.chars().take(40).collect()
    }
}

/// Where one service's backups live on this computer: <backup>/<server>-<service>/.
pub(crate) fn backup_dir(base: &str, server: &str, label: &str) -> Result<PathBuf> {
    let base = PathBuf::from(base.trim());
    if base.as_os_str().is_empty()
        || !base.is_absolute()
        || base.to_string_lossy().chars().any(|c| c.is_control())
    {
        return Err("Choose the backup folder on this computer first.".into());
    }
    Ok(base.join(format!("{}-{}", slug(server), slug(label))))
}

/// A backup folder name is the time stamp made by `stamp()`: digits and dashes only.
pub(crate) fn valid_stamp(n: &str) -> bool {
    !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_digit() || b == b'-')
}
