use crate::process::askpass_file;
use crate::proxy::{clean_proxy, load_proxy, skips_proxy};
use crate::ssh::{ssh_login, ssh_opts};
use crate::storage::Store;
use crate::{err, Result};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::{Emitter, Manager, State};

/// One interactive ssh session running on a pseudo-terminal.
struct Term {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    helper: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct Terms(Mutex<HashMap<u32, Term>>);

static NEXT_TERM: AtomicU32 = AtomicU32::new(1);

#[derive(Serialize)]
pub(crate) struct TermOpened {
    id: u32,
    /// The SOCKS5 proxy this session goes through, if any.
    proxy: Option<String>,
}

#[derive(Serialize, Clone)]
struct TermData {
    id: u32,
    data: String,
}

fn end_term(app: &tauri::AppHandle, id: u32) {
    let removed = app
        .state::<Terms>()
        .0
        .lock()
        .ok()
        .and_then(|mut m| m.remove(&id));
    if let Some(mut t) = removed {
        let _ = t.child.kill();
        if let Some(h) = t.helper {
            let _ = fs::remove_file(h);
        }
    }
}

/// Opens a terminal on a pty: `ssh` to the given server, or (with no server)
/// the user's own login shell on this computer. Output is streamed as
/// `term-data` events (base64); a `term-exit` event is sent when it ends.
#[tauri::command]
pub(crate) fn term_open(
    app: tauri::AppHandle,
    store: State<Store>,
    terms: State<Terms>,
    id: Option<i64>,
    // For a local shell: the server picked on the page, whose "connect directly" setting applies.
    context: Option<i64>,
    cols: u16,
    rows: u16,
) -> Result<TermOpened> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: rows.max(2),
            cols: cols.max(10),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(err)?;
    let mut helper: Option<PathBuf> = None;
    let mut proxy_used: Option<String> = None;
    let mut cmd = match id {
        Some(id) => {
            let (target, pw) = ssh_login(&store.db()?, id)?;
            proxy_used = target.proxy.clone();
            // Interactive: prompts (password, passphrase) may reach the terminal.
            let mut opts = ssh_opts(true, &target);
            if pw.is_none() {
                for o in opts
                    .iter_mut()
                    .filter(|o| o.as_str() == "StrictHostKeyChecking=yes")
                {
                    *o = "StrictHostKeyChecking=ask".into();
                }
            }
            let mut cmd = CommandBuilder::new("ssh");
            cmd.args(opts);
            cmd.args(["-tt", "--", target.dest.as_str()]);
            if let Some(p) = &pw {
                let h = askpass_file().map_err(err)?;
                cmd.env("SSH_ASKPASS", &h);
                cmd.env("SSH_ASKPASS_REQUIRE", "force");
                cmd.env("SERVER_MANAGER_SSH_PASS", p);
                helper = Some(h);
            }
            cmd
        }
        None => {
            // Local shell: the user's login shell, started in their home folder.
            let shell = if cfg!(windows) {
                "powershell.exe".to_string()
            } else {
                std::env::var("SHELL")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "/bin/zsh".into())
            };
            let mut cmd = CommandBuilder::new(shell);
            if cfg!(unix) {
                cmd.arg("-l");
            }
            if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
            {
                cmd.cwd(home);
            }
            // With the proxy switch on, tools like curl and git use it too.
            let db = store.db()?;
            let (addr, on) = load_proxy(&db);
            let direct = context.map_or(false, |c| skips_proxy(&db, c));
            if on && !direct && clean_proxy(&addr).is_ok() {
                let url = format!("socks5h://{addr}");
                for k in ["ALL_PROXY", "all_proxy"] {
                    cmd.env(k, &url);
                }
                for k in ["NO_PROXY", "no_proxy"] {
                    cmd.env(k, "localhost,127.0.0.1,::1");
                }
                proxy_used = Some(addr);
            }
            // Apps started from Finder have no locale; keep UTF-8 working.
            if std::env::var_os("LANG").is_none() {
                cmd.env("LANG", "en_US.UTF-8");
            }
            cmd
        }
    };
    cmd.env("TERM", "xterm-256color");
    let child = pair.slave.spawn_command(cmd).map_err(|e| {
        if let Some(h) = &helper {
            let _ = fs::remove_file(h);
        }
        format!("Could not start ssh: {e}")
    })?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(err)?;
    let writer = pair.master.take_writer().map_err(err)?;
    let tid = NEXT_TERM.fetch_add(1, Ordering::SeqCst);
    terms.0.lock().map_err(err)?.insert(
        tid,
        Term {
            writer,
            master: pair.master,
            child,
            helper,
        },
    );
    std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let _ = app.emit(
                        "term-data",
                        TermData {
                            id: tid,
                            data: STANDARD.encode(&buf[..n]),
                        },
                    );
                }
            }
        }
        end_term(&app, tid);
        let _ = app.emit("term-exit", tid);
    });
    Ok(TermOpened {
        id: tid,
        proxy: proxy_used,
    })
}

#[tauri::command]
pub(crate) fn term_write(terms: State<Terms>, id: u32, data: String) -> Result<()> {
    let mut m = terms.0.lock().map_err(err)?;
    let t = m.get_mut(&id).ok_or("The terminal session has ended.")?;
    t.writer.write_all(data.as_bytes()).map_err(err)?;
    t.writer.flush().map_err(err)
}

#[tauri::command]
pub(crate) fn term_resize(terms: State<Terms>, id: u32, cols: u16, rows: u16) -> Result<()> {
    let m = terms.0.lock().map_err(err)?;
    if let Some(t) = m.get(&id) {
        t.master
            .resize(PtySize {
                rows: rows.max(2),
                cols: cols.max(10),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(err)?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn term_close(app: tauri::AppHandle, id: u32) {
    end_term(&app, id);
}
