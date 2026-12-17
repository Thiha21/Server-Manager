use serde::Serialize;
use tauri::Emitter;

#[derive(Serialize, Clone)]
struct Progress<'a> {
    job: &'a str,
    n: u8,
    of: u8,
    label: &'a str,
}

pub(crate) fn step(app: &tauri::AppHandle, job: &str, n: u8, of: u8, label: &str) {
    let _ = app.emit("progress", Progress { job, n, of, label });
}
