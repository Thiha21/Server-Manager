import { useState, useEffect } from "react";
import { ask, open } from "@tauri-apps/plugin-dialog";
import { request } from "../../services/commands";

export function Postgres({
  id,
  service,
  host,
}: {
  id: number;
  service: string;
  host: string;
}) {
  const key = "postgres." + id + "." + service;
  const [cfg, setCfg] = useState({
    host: "",
    port: 5432,
    user: "postgres",
    database: "postgres",
    container: "",
    backup: "",
  });
  const [busy, setBusy] = useState(false),
    [msg, setMsg] = useState(""),
    [files, setFiles] = useState<string[]>([]),
    [name, setName] = useState(""),
    [newDb, setNewDb] = useState(""),
    [tick, refresh] = useState(0);
  useEffect(() => {
    request("setting", { key })
      .then((v) => {
        if (v) setCfg(JSON.parse(v));
      })
      .catch((e) => setMsg(String(e)));
  }, [key]);
  useEffect(() => {
    let live = true;
    setFiles([]);
    setName("");
    if (cfg.backup)
      request("postgres_backups", { id, service, cfg })
        .then((v) => {
          if (live) {
            setFiles(v);
            setName(v[0] ?? "");
          }
        })
        .catch(() => {});
    return () => {
      live = false;
    };
  }, [cfg, tick]);
  async function run(action: string) {
    if (
      action === "restore" &&
      !(await ask(
        "Restore " +
          name +
          " to a new database named " +
          newDb +
          " on " +
          host +
          "? Only restore trusted backups. Ownership and grants are skipped.",
        { title: "Restore PostgreSQL backup" },
      ))
    )
      return;
    setBusy(true);
    setMsg("");
    try {
      await request("save_setting", { key, value: JSON.stringify(cfg) });
      if (action === "save") setMsg("Connection settings saved.");
      else {
        setMsg(
          await request("postgres_action", {
            id,
            service,
            cfg,
            action,
            newDb,
            name,
          }),
        );
        if (action === "backup") refresh((t) => t + 1);
      }
    } catch (e) {
      setMsg(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>PostgreSQL connection</h2>
      </div>
      <p className="empty">
        Runs PostgreSQL tools over SSH. Use local authentication or configure
        .pgpass for the account running the tools on the server or in Docker.
      </p>
      <div className="mq">
        {(["container", "host", "port", "user", "database"] as const).map(
          (k, i) => (
            <label key={k}>
              {
                [
                  "Docker container (blank for native)",
                  "Database host (blank for local socket)",
                  "Port",
                  "Database user",
                  "Database to check and back up",
                ][i]
              }
              <input
                disabled={busy}
                type={k === "port" ? "number" : "text"}
                value={cfg[k]}
                onChange={(e) =>
                  setCfg({
                    ...cfg,
                    [k]: k === "port" ? Number(e.target.value) : e.target.value,
                  })
                }
              />
            </label>
          ),
        )}
        <div className="row">
          <button disabled={busy} onClick={() => run("save")}>
            Save settings
          </button>
          <button
            className="primary"
            disabled={busy}
            onClick={() => run("check")}
          >
            Check and list databases
          </button>
        </div>
        <h2>Database backups</h2>
        <label>
          Backup folder on this computer
          <span className="row">
            <input
              className="grow"
              disabled={busy}
              value={cfg.backup}
              onChange={(e) => setCfg({ ...cfg, backup: e.target.value })}
            />
            <button
              disabled={busy}
              onClick={async () => {
                const folder = await open({ directory: true });
                if (typeof folder === "string")
                  setCfg({ ...cfg, backup: folder });
              }}
            >
              Choose…
            </button>
          </span>
        </label>
        <div className="row">
          <button disabled={busy || !cfg.backup} onClick={() => run("backup")}>
            Back up now
          </button>
        </div>
        <label>
          Local backup for {cfg.database}
          <select
            value={name}
            disabled={busy || !files.length}
            onChange={(e) => setName(e.target.value)}
          >
            {!files.length && <option>No backups yet</option>}
            {files.map((f) => (
              <option key={f}>{f}</option>
            ))}
          </select>
        </label>
        <label>
          Restore into a new database
          <input
            disabled={busy}
            placeholder="app_restored"
            value={newDb}
            onChange={(e) => setNewDb(e.target.value)}
          />
          <small>
            Requires permission to create databases. Existing databases are
            never replaced.
          </small>
        </label>
        <div className="row">
          <button
            disabled={busy || !name || !newDb || newDb === cfg.database}
            onClick={() => run("restore")}
          >
            Restore copy…
          </button>
        </div>
      </div>
      {busy ? <p>Working…</p> : msg && <pre>{msg}</pre>}
    </section>
  );
}
