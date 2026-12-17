import React, { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ask, open } from "@tauri-apps/plugin-dialog";
import {
  Server as ServerIcon,
  Package,
  Database,
  Network,
  Layers,
  ChevronRight,
  Plus,
  X,
  MapPin,
  Terminal,
  RefreshCw,
  Settings2,
  ArrowLeft,
  FolderOpen,
  Monitor,
  History,
  HardDrive,
  Play,
  Globe,
  MemoryStick,
  File as FileIcon,
  Folder,
  Upload,
  Download,
  ArrowUp,
  House,
  Sun,
  Moon,
  Copy,
  Check,
} from "lucide-react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import "./style.css";
type Theme = "system" | "light" | "dark";
const THEME_KEY = "theme";
function savedTheme(): Theme {
  try {
    const v = localStorage.getItem(THEME_KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}
const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");
function applyTheme(t: Theme) {
  const dark = t === "dark" || (t === "system" && darkQuery.matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}
// Applied before the first render so there is no light flash on startup.
applyTheme(savedTheme());
type Service =
  "postgres" | "dotnet" | "mongo" | "redis" | "backend" | "xray" | "ui";
type Kind = Service | CustomKind;
type CustomKind = Service | "other";
type Custom = { key: string; name: string; kind: CustomKind };
type Server = {
  id: number | null;
  name: string;
  region: string;
  host: string;
  login: string;
  services: Service[];
  hasPassword?: boolean;
  keyFile?: string | null;
  custom?: Custom[];
  skipProxy?: boolean;
};
const names = {
  mongo: "MongoDB",
  redis: "Redis",
  postgres: "PostgreSQL",
  dotnet: ".NET backend",
  backend: "Node.js API",
  ui: "UI Server",
  xray: "Xray",
};
const icons = {
  mongo: Database,
  postgres: Database,
  dotnet: Layers,
  redis: MemoryStick,
  backend: Layers,
  ui: Globe,
  xray: Network,
};
const details = {
  mongo: "Database and replica set",
  postgres: "PostgreSQL databases and backups",
  dotnet: ".NET API · Release publish and appsettings",
  redis: "In-memory cache and queue",
  backend: "Application API and scheduler",
  ui: "Web frontend (static files)",
  xray: "VPN core and management agent",
};
const customKinds: [CustomKind, string][] = [
  ["mongo", names.mongo],
  ["postgres", names.postgres],
  ["redis", names.redis],
  ["backend", names.backend],
  ["dotnet", names.dotnet],
  ["ui", names.ui],
  ["xray", names.xray],
  ["other", "Other (listed only)"],
];
const customDetails = { ...details, other: "Custom service" };
const customIcons = { ...icons, other: HardDrive };
/** Name, kind, icon and description of a built-in or custom service. */
function meta(server: Server, key: string) {
  const c = server.custom?.find((x) => x.key === key);
  if (c)
    return {
      name: c.name,
      kind: c.kind as Kind,
      Icon: customIcons[c.kind],
      detail: customDetails[c.kind],
    };
  const k = key as Service;
  return {
    name: names[k],
    kind: k as Kind,
    Icon: icons[k],
    detail: details[k],
  };
}
const allKeys = (s: Server): string[] => [
  ...s.services,
  ...(s.custom ?? []).map((c) => c.key),
];
const isMac = /Mac/i.test(navigator.userAgent);
const keys: Service[] = [
  "mongo",
  "postgres",
  "redis",
  "backend",
  "dotnet",
  "ui",
  "xray",
];
const blank: Server = {
  id: null,
  name: "",
  region: "",
  host: "",
  login: "root",
  services: [],
  custom: [],
};
// Edit built-in and named services together while retaining stored deployment keys.
function editProfile(server: Server): Server {
  return {
    ...server,
    custom: [
      ...server.services.map((kind) => ({
        key: kind,
        kind,
        name: names[kind],
      })),
      ...(server.custom ?? []),
    ],
  };
}
function profileToSave(edit: Server): Server {
  const services: Service[] = [];
  const custom: Custom[] = [];
  for (const row of edit.custom ?? []) {
    if (row.key === row.kind && row.kind !== "other") {
      services.push(row.kind);
    } else {
      custom.push({
        ...row,
        name:
          row.name.trim() || (row.kind === "other" ? "Other" : names[row.kind]),
      });
    }
  }
  return { ...edit, services, custom };
}
type Res = { ok: boolean; title: string; text: string };
const good = (title: string, text = ""): Res => ({ ok: true, title, text });
const bad = (title: string, e: unknown): Res => ({
  ok: false,
  title,
  text: String(e),
});
/** Short outcome of a build or deploy: success or failure, and the reason. */
function ResultBox({ r }: { r: Res | null }) {
  if (!r) return null;
  let text = r.text.replace(/^✔ /, "").trim();
  if (!r.ok && text.toLowerCase().startsWith(r.title.toLowerCase() + ".")) {
    text = text.slice(r.title.length + 1).trim();
  }
  return (
    <div
      className={r.ok ? "result ok" : "result bad"}
      role={r.ok ? "status" : "alert"}
    >
      <strong>{r.title}</strong>
      {text && <pre>{text}</pre>}
    </div>
  );
}
type Step = { job: string; n: number; of: number; label: string };
function Progress({ job, busy }: { job: string; busy: boolean }) {
  const [step, setStep] = useState<Step | null>(null),
    [secs, setSecs] = useState(0);
  useEffect(() => {
    let off: (() => void) | undefined,
      gone = false;
    listen<Step>("progress", (e) => {
      if (e.payload.job === job) setStep(e.payload);
    }).then((f) => (gone ? f() : (off = f)));
    return () => {
      gone = true;
      off?.();
    };
  }, [job]);
  useEffect(() => {
    if (!busy) return;
    setStep(null);
    setSecs(0);
    const t = setInterval(() => setSecs((s) => s + 1), 1000);
    return () => clearInterval(t);
  }, [busy]);
  if (!busy) return null;
  const time = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
  return (
    <div className="progress">
      <div
        className="track"
        role="progressbar"
        aria-label={step ? step.label : "Working"}
      >
        {step ? (
          <>
            <i
              className="done"
              style={{ width: `${((step.n - 1) / step.of) * 100}%` }}
            />
            <i
              className="active"
              style={{
                left: `${((step.n - 1) / step.of) * 100}%`,
                width: `${100 / step.of}%`,
              }}
            />
          </>
        ) : (
          <i className="active wide" />
        )}
      </div>
      <small>
        {step ? `Step ${step.n} of ${step.of} · ${step.label}` : "Working…"} ·{" "}
        {time}
      </small>
    </div>
  );
}
function ServiceBuild({
  service,
  kind,
  serverId,
  host,
}: {
  service: string;
  kind: Kind;
  serverId: number;
  host: string;
}) {
  const [folder, setFolder] = useState(""),
    [res, setRes] = useState<Res | null>(null),
    [busy, setBusy] = useState(false),
    [cfg, setCfg] = useState({
      remote: "",
      outdir: "dist",
      manager: kind === "dotnet" ? "systemd" : "pm2",
      project: "",
      runtime: "linux-x64",
      standalone: false,
      settings: "appsettings.json",
      pm2: "",
      restart: "",
      envpath: "",
      exclude: "",
      backup: "",
    }),
    [confirm, setConfirm] = useState(false),
    [backups, setBackups] = useState<string[]>([]),
    [pick, setPick] = useState(""),
    [backupTick, setBackupTick] = useState(0),
    [restoreConfirm, setRestoreConfirm] = useState(false);
  const key =
    service !== "dotnet" && keys.includes(service as Service)
      ? "source." + service
      : `source.${serverId}.${service}`;
  const dkey = `deploy.${serverId}.${service}`;
  const isUi = kind === "ui",
    net = kind === "dotnet";
  const [saved, setSaved] = useState("");
  const [processResult, setProcessResult] = useState("");
  const configKey = JSON.stringify([
    cfg.remote,
    cfg.envpath,
    cfg.manager,
    cfg.pm2,
    cfg.settings,
  ]);
  async function processAction(action: string) {
    if (
      ["start", "stop", "restart"].includes(action) &&
      !(await ask(action + " " + cfg.pm2 + " on " + host + "?", {
        title: "Confirm service action",
      }))
    )
      return;
    setBusy(true);
    setProcessResult("");
    try {
      setProcessResult(
        await invoke<string>("process_action", {
          id: serverId,
          service,
          action,
        }),
      );
    } catch (e) {
      setProcessResult(String(e));
    } finally {
      setBusy(false);
    }
  }
  const cfgOk = cfg.remote.startsWith("/") && (isUi || !!cfg.pm2);
  useEffect(() => {
    invoke<string>("setting", { key: dkey })
      .then((v) => {
        if (v) {
          const initial = { ...cfg, ...JSON.parse(v) };
          setCfg(initial);
          setSaved(
            JSON.stringify([
              initial.remote,
              initial.envpath,
              initial.manager,
              initial.pm2,
              initial.settings,
            ]),
          );
        }
      })
      .catch((e) => setRes(bad("Failed", e)));
  }, [dkey]);
  // Only static sites accept a custom reload command.
  const deployJson = () =>
    JSON.stringify(isUi ? { ...cfg, pm2: "" } : { ...cfg, restart: "" });
  async function saveCfg() {
    try {
      await invoke("save_setting", { key: dkey, value: deployJson() });
      setSaved(configKey);
      setRes(good("Deploy settings saved"));
    } catch (e) {
      setRes(bad("Could not save", e));
    }
  }
  // The backups already saved in the backup folder, newest first.
  useEffect(() => {
    if (!cfg.backup.startsWith("/")) {
      setBackups([]);
      return;
    }
    invoke<string[]>("backup_list", {
      id: serverId,
      service,
      folder: cfg.backup,
    })
      .then((l) => {
        setBackups(l);
        setPick((p) => (l.includes(p) ? p : (l[0] ?? "")));
      })
      .catch(() => setBackups([]));
  }, [cfg.backup, serverId, service, backupTick]);
  const when = (n: string) =>
    n.replace(
      /^(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})$/,
      "$1-$2-$3 $4:$5:$6",
    );
  async function restore() {
    if (!restoreConfirm) return setRestoreConfirm(true);
    setRestoreConfirm(false);
    setBusy(true);
    setRes(null);
    try {
      await invoke("save_setting", { key: dkey, value: deployJson() });
      setSaved(configKey);
      setRes(
        good(
          "Restore succeeded",
          await invoke<string>("restore_service", {
            id: serverId,
            service,
            name: pick,
          }),
        ),
      );
    } catch (e) {
      setRes(bad("Restore failed", e));
    } finally {
      setBusy(false);
    }
  }
  async function chooseBackup() {
    try {
      const f = await open({ directory: true });
      if (typeof f === "string") setCfg({ ...cfg, backup: f });
    } catch (e) {
      setRes(bad("Failed", e));
    }
  }
  async function backup() {
    setBusy(true);
    setRes(null);
    try {
      await invoke("save_setting", { key: dkey, value: deployJson() });
      setSaved(configKey);
      setRes(
        good(
          "Backup saved",
          await invoke<string>("backup_service", { id: serverId, service }),
        ),
      );
      setBackupTick((t) => t + 1);
    } catch (e) {
      setRes(bad("Backup failed", e));
    } finally {
      setBusy(false);
    }
  }
  async function deploy() {
    if (!confirm) return setConfirm(true);
    setConfirm(false);
    setBusy(true);
    setRes(null);
    try {
      await invoke("save_setting", { key: dkey, value: deployJson() });
      setSaved(configKey);
      setRes(
        good(
          "Deploy succeeded",
          await invoke<string>("deploy_service", {
            id: serverId,
            service,
            folder,
          }),
        ),
      );
    } catch (e) {
      setRes(bad("Deploy failed", e));
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => {
    invoke<string>("setting", { key })
      .then(setFolder)
      .catch((e) => setRes(bad("Failed", e)));
  }, [key]);
  async function choose() {
    try {
      const f = await open({ directory: true });
      if (typeof f === "string") {
        await invoke("save_setting", { key, value: f });
        setFolder(f);
        setRes(null);
      }
    } catch (e) {
      setRes(bad("Failed", e));
    }
  }
  async function build() {
    setBusy(true);
    setRes(null);
    try {
      setRes(
        good(
          "Build succeeded",
          net
            ? await invoke<string>("check_publish", {
                folder,
                project: cfg.project,
                runtime: cfg.runtime,
                standalone: cfg.standalone,
              })
            : await invoke<string>("build_service", { folder }),
        ),
      );
    } catch (e) {
      setRes(bad("Build failed", e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>Local build</h2>
        <button
          className="primary"
          disabled={!folder || busy || (net && !cfg.project)}
          onClick={build}
        >
          {busy ? "Building…" : "Build release"}
        </button>
      </div>
      <div className="service">
        <FolderOpen size={19} />
        <div className="grow">
          <strong>Source folder</strong>
          <small>
            {folder ||
              (net
                ? "Choose the folder containing the API project"
                : "Choose the package containing the build script")}
          </small>
        </div>
        <button disabled={busy} onClick={choose}>
          Choose…
        </button>
      </div>
      {net && (
        <div className="mq">
          <label>
            Project file relative to source folder
            <input
              placeholder="MyApi.csproj"
              value={cfg.project}
              onChange={(e) => setCfg({ ...cfg, project: e.target.value })}
            />
          </label>
          <label>
            Linux target
            <select
              value={cfg.runtime}
              onChange={(e) => setCfg({ ...cfg, runtime: e.target.value })}
            >
              {[
                "linux-x64",
                "linux-arm64",
                "linux-musl-x64",
                "linux-musl-arm64",
              ].map((r) => (
                <option key={r}>{r}</option>
              ))}
            </select>
          </label>
          <label className="check">
            <input
              type="checkbox"
              checked={cfg.standalone}
              onChange={(e) => setCfg({ ...cfg, standalone: e.target.checked })}
            />
            Include the .NET runtime
          </label>
          <small>
            Release files go directly into the remote folder. Existing
            appsettings*.json and .env files are preserved on deploy and
            restore. Configure them separately before first use.
          </small>
        </div>
      )}
      <div className="sectionHead" style={{ marginTop: 18 }}>
        <h2>Deploy</h2>
        <button
          className="primary"
          disabled={!folder || !cfgOk || busy || (net && !cfg.project)}
          onClick={deploy}
        >
          {busy ? "Working…" : "Build & deploy"}
        </button>
      </div>
      {confirm && (
        <ConfirmDialog
          title={`Deploy to ${host}?`}
          confirmLabel="Deploy"
          onConfirm={deploy}
          onCancel={() => setConfirm(false)}
        >
          This uploads the project to <strong>{host}</strong> and restarts the
          service. Your current files on the server are replaced.
        </ConfirmDialog>
      )}
      <div className="mq">
        <label>
          Remote folder
          <input
            placeholder={isUi ? "/var/www/my-app" : "/opt/app/backend"}
            value={cfg.remote}
            onChange={(e) => setCfg({ ...cfg, remote: e.target.value })}
          />
        </label>
        {!net && (
          <label>
            Build output folder
            <input
              placeholder="dist"
              value={cfg.outdir}
              onChange={(e) => setCfg({ ...cfg, outdir: e.target.value })}
            />
            <small>
              Leave empty if the project has no build script: deploy then
              uploads the whole source folder, except node_modules, .git, .env
              and log.
            </small>
          </label>
        )}{" "}
        <label>
          Ignore paths (optional, one per line)
          <textarea
            rows={3}
            spellCheck={false}
            placeholder={"uploads/\n*.mp4\nimages/user-content/"}
            value={cfg.exclude}
            onChange={(e) => setCfg({ ...cfg, exclude: e.target.value })}
          />
          <small>
            Relative to the folder being uploaded. These files are not uploaded,
            so existing copies on the server are never overwritten. Wildcards
            like * work; a trailing / means a folder.
          </small>
        </label>
        {!isUi && (
          <label>
            Service manager
            <select
              value={cfg.manager}
              onChange={(e) => setCfg({ ...cfg, manager: e.target.value })}
            >
              <option value="pm2">PM2</option>
              <option value="systemd">systemd</option>
            </select>
          </label>
        )}
        {!isUi && (
          <label>
            {cfg.manager === "systemd"
              ? "Existing systemd service"
              : "Existing PM2 process"}
            <input
              placeholder="my-backend"
              value={cfg.pm2}
              onChange={(e) => setCfg({ ...cfg, pm2: e.target.value })}
            />
          </label>
        )}
        {isUi && (
          <label>
            Reload command (optional, e.g. after changing nginx)
            <input
              placeholder="nginx -s reload"
              value={cfg.restart}
              onChange={(e) => setCfg({ ...cfg, restart: e.target.value })}
            />
          </label>
        )}
        {!isUi && (
          <label>
            {net
              ? "Settings filename in remote folder"
              : ".env path on server (optional)"}
            {net ? (
              <input
                value={cfg.settings}
                onChange={(e) => setCfg({ ...cfg, settings: e.target.value })}
                placeholder="appsettings.Production.json"
              />
            ) : (
              <input
                placeholder={(cfg.remote || "/remote/folder") + "/.env"}
                value={cfg.envpath}
                onChange={(e) => setCfg({ ...cfg, envpath: e.target.value })}
              />
            )}
          </label>
        )}
        <label>
          Backup folder on this computer
          <span className="row">
            <input
              className="grow"
              placeholder="/Users/you/Backups"
              value={cfg.backup}
              onChange={(e) => setCfg({ ...cfg, backup: e.target.value })}
            />
            <button type="button" disabled={busy} onClick={chooseBackup}>
              Choose…
            </button>
          </span>
          <small>
            “Back up now” copies the remote folder here (without node_modules),
            into a new folder named with the date and time. Nothing on the
            server is changed.
          </small>
        </label>
        <label>
          Restore a backup (roll back)
          <span className="row">
            <select
              className="grow"
              value={pick}
              disabled={busy || backups.length === 0}
              onChange={(e) => {
                setPick(e.target.value);
                setRestoreConfirm(false);
              }}
            >
              {backups.length === 0 && <option value="">No backups yet</option>}
              {backups.map((b) => (
                <option key={b} value={b}>
                  {when(b)}
                </option>
              ))}
            </select>
            <button
              type="button"
              disabled={busy || !pick || !cfg.remote.startsWith("/") || !cfgOk}
              onClick={restore}
            >
              Restore…
            </button>
          </span>
          <small>
            Copies the chosen backup back to the server and restarts the
            service. Files are overwritten, never deleted, and the server’s .env
            and node_modules are left as they are.
          </small>
        </label>
        {restoreConfirm && (
          <ConfirmDialog
            title={`Restore this backup to ${host}?`}
            confirmLabel="Restore"
            onConfirm={restore}
            onCancel={() => setRestoreConfirm(false)}
          >
            This copies the backup <strong>{when(pick)}</strong> back to{" "}
            <strong>{host}</strong> and restarts the service. Files on the
            server are overwritten.
          </ConfirmDialog>
        )}
        <div className="row">
          <button disabled={busy} onClick={saveCfg}>
            Save deploy settings
          </button>
          <button
            disabled={
              busy || !cfg.remote.startsWith("/") || !cfg.backup.startsWith("/")
            }
            onClick={backup}
          >
            {busy ? "Working…" : "Back up now"}
          </button>
        </div>
      </div>
      <Progress job="deploy" busy={busy} />
      <ResultBox r={res} />
      {!isUi &&
        (saved === configKey ? (
          <>
            <div className="sectionHead" style={{ marginTop: 18 }}>
              <h2>
                Service controls ·{" "}
                {cfg.manager === "systemd" ? "systemd" : "PM2"}
              </h2>
            </div>
            <div className="row">
              {["status", "logs", "start", "restart", "stop"].map((action) => (
                <button
                  key={action}
                  disabled={busy || !cfg.pm2}
                  onClick={() => processAction(action)}
                >
                  {action[0].toUpperCase() + action.slice(1)}
                </button>
              ))}
            </div>
            {processResult && <pre>{processResult}</pre>}
            <EnvEditor
              key={configKey}
              serverId={serverId}
              service={service}
              host={host}
              json={net}
              filename={net ? cfg.settings : ".env"}
            />
          </>
        ) : (
          <p className="empty">
            Save deploy settings to manage the service and its configuration.
          </p>
        ))}
    </section>
  );
}
function MongoSettings({ serverId }: { serverId: number }) {
  const key = `check.${serverId}.mongo`;
  const [cfg, setCfg] = useState({ mode: "docker", container: "" });
  const [msg, setMsg] = useState("");
  useEffect(() => {
    invoke<string>("setting", { key })
      .then((v) => v && setCfg((c) => ({ ...c, ...JSON.parse(v) })))
      .catch((e) => setMsg(String(e)));
  }, [key]);
  async function save() {
    try {
      await invoke("save_setting", { key, value: JSON.stringify(cfg) });
      setMsg("Saved.");
    } catch (e) {
      setMsg(String(e));
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>MongoDB connection</h2>
      </div>
      <div className="mq">
        <label>
          MongoDB runs
          <select
            value={cfg.mode}
            onChange={(e) => setCfg({ ...cfg, mode: e.target.value })}
          >
            <option value="docker">In a Docker container</option>
            <option value="host">Directly on the server (mongosh)</option>
          </select>
        </label>
        {cfg.mode !== "host" && (
          <label>
            Container name
            <input
              spellCheck={false}
              placeholder="mongo"
              value={cfg.container}
              onChange={(e) => setCfg({ ...cfg, container: e.target.value })}
            />
            <small>Used by the query box. Blank means mongo.</small>
          </label>
        )}
        <div className="row">
          <button onClick={save}>Save</button>
          {msg && <small>{msg}</small>}
        </div>
      </div>
    </section>
  );
}
function RedisSettings({ serverId }: { serverId: number }) {
  const shownKey = `redis.shown.${serverId}`;
  const [url, setUrl] = useState(""),
    [shown, setShown] = useState(""),
    [busy, setBusy] = useState(false),
    [msg, setMsg] = useState(""),
    [res, setRes] = useState<Res | null>(null);
  useEffect(() => {
    invoke<string>("setting", { key: shownKey })
      .then((v) => {
        setUrl(v);
        setShown(v);
      })
      .catch((e) => setMsg(String(e)));
  }, [shownKey]);
  async function save() {
    try {
      const v = await invoke<string>("redis_save", { id: serverId, url });
      setUrl(v);
      setShown(v);
      setMsg("Saved. A password is kept in the Keychain.");
    } catch (e) {
      setMsg(String(e));
    }
  }
  async function forget() {
    try {
      await invoke("redis_forget", { id: serverId });
      setUrl("");
      setShown("");
      setRes(null);
      setMsg("Removed.");
    } catch (e) {
      setMsg(String(e));
    }
  }
  async function check() {
    setBusy(true);
    setRes(null);
    try {
      setRes(
        good(
          "Redis is running",
          await invoke<string>("redis_check", {
            id: serverId,
            url: url === shown ? null : url,
          }),
        ),
      );
    } catch (e) {
      setRes(bad("Redis is not running", e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>Redis connection</h2>
        <button className="primary" disabled={busy} onClick={check}>
          {busy ? "Checking…" : "Check"}
        </button>
      </div>
      <div className="mq">
        <label>
          Connection string
          <input
            spellCheck={false}
            placeholder="redis://127.0.0.1:6379"
            value={url}
            onChange={(e) => {
              setUrl(e.target.value);
              setMsg("");
            }}
          />
          <small>
            Format: redis://:PASSWORD@host:port. The check runs on the server,
            so 127.0.0.1 means the server itself. Blank uses
            redis://127.0.0.1:6379.
          </small>
        </label>
        <div className="row">
          <button disabled={!url || url === shown} onClick={save}>
            Save
          </button>
          {shown && <button onClick={forget}>Remove saved</button>}
          {msg && <small>{msg}</small>}
        </div>
      </div>
      <ResultBox r={res} />
    </section>
  );
}
/** A result box with a button that copies its text. */
function OutputBox({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const t = setTimeout(() => setCopied(false), 1500);
    return () => clearTimeout(t);
  }, [copied]);
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      ta.remove();
    }
    setCopied(true);
  }
  return (
    <div className="outBox">
      <button
        type="button"
        className="copyBtn"
        onClick={copy}
        title={copied ? "Copied" : "Copy result"}
        aria-label={copied ? "Copied" : "Copy result"}
      >
        {copied ? <Check size={14} /> : <Copy size={14} />}
      </button>
      <pre>{text}</pre>
    </div>
  );
}
/** A popup that asks before something risky runs. Escape or a click outside cancels. */
function ConfirmDialog({
  title,
  confirmLabel,
  onConfirm,
  onCancel,
  children,
}: {
  title: string;
  confirmLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  children: React.ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    if (d && !d.open) d.showModal();
    return () => d?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className="confirmDlg"
      aria-labelledby="confirm-title"
      onCancel={(e) => {
        e.preventDefault();
        onCancel();
      }}
      onClick={(e) => {
        if (e.target === ref.current) onCancel();
      }}
    >
      <div className="confirmBody">
        <h3 id="confirm-title">{title}</h3>
        <div className="confirmText">{children}</div>
      </div>
      <div className="foot">
        <button type="button" autoFocus onClick={onCancel}>
          Cancel
        </button>
        <button type="button" className="danger" onClick={onConfirm}>
          {confirmLabel}
        </button>
      </div>
    </dialog>
  );
}
function EnvEditor({
  filename,
  json,
  serverId,
  service,
  host,
}: {
  filename: string;
  json: boolean;
  serverId: number;
  service: string;
  host: string;
}) {
  const [text, setText] = useState<string | null>(null),
    [orig, setOrig] = useState(""),
    [restart, setRestart] = useState(true),
    [confirm, setConfirm] = useState(false),
    [busy, setBusy] = useState(false),
    [msg, setMsg] = useState("");
  const [create, setCreate] = useState(false);
  const [shown, show] = useState(false);
  const dirty = text !== null && text !== orig;
  async function load() {
    setBusy(true);
    setMsg("");
    setConfirm(false);
    try {
      const t = await invoke<string>("env_read", { id: serverId, service });
      setCreate(false);
      setText(t);
      show(false);
      setOrig(t);
    } catch (e) {
      setMsg(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function save() {
    if (json) {
      try {
        const obj = JSON.parse(text ?? "");
        if (!obj || Array.isArray(obj) || typeof obj !== "object")
          throw Error("Expected a JSON object");
      } catch (e) {
        setMsg(String(e));
        return;
      }
    }
    if (!confirm) return setConfirm(true);
    setConfirm(false);
    setBusy(true);
    setMsg("");
    try {
      setMsg(
        await invoke<string>("env_write", {
          id: serverId,
          service,
          content: text,
          create,
          restart,
        }),
      );
      setCreate(false);
      setOrig(text ?? "");
    } catch (e) {
      setMsg(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <div className="sectionHead" style={{ marginTop: 18 }}>
        <h2>{json ? filename : "Environment file"}</h2>
        <button disabled={busy} onClick={load}>
          {text === null ? "Load " + filename : "Reload"}
        </button>
      </div>
      <p className="empty">
        Reads the file on the server using the saved deploy settings. Contents
        stay in memory only. A backup is made on the server before saving.
      </p>
      {json && text === null && (
        <button
          disabled={busy}
          onClick={() => {
            setText("{}");
            setCreate(true);
            show(true);
            setRestart(false);
            setMsg(
              "New files are private to the SSH user. Ensure the service account can read the file before starting.",
            );
          }}
        >
          Create missing file…
        </button>
      )}
      {text !== null && (
        <div className="mq">
          {json && (
            <button
              onClick={() => {
                show(!shown);
                setConfirm(false);
              }}
            >
              {shown ? "Hide settings" : "Reveal and edit settings"}
            </button>
          )}
          {(!json || shown) && (
            <textarea
              disabled={busy}
              rows={12}
              spellCheck={false}
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setConfirm(false);
              }}
            />
          )}
          <label className="check">
            <input
              type="checkbox"
              checked={restart}
              onChange={(e) => setRestart(e.target.checked)}
            />
            Restart service after saving
          </label>
          <div className="row">
            <button
              className="primary"
              disabled={busy || !dirty || (json && !shown)}
              onClick={save}
            >
              {busy ? "Working…" : "Save to server"}
            </button>
            {!dirty && <small>No changes.</small>}
          </div>
          {confirm && (
            <ConfirmDialog
              title={`${create ? "Create" : "Overwrite"} ${filename} on ${host}?`}
              confirmLabel={create ? "Create file" : "Overwrite file"}
              onConfirm={save}
              onCancel={() => setConfirm(false)}
            >
              This {create ? "creates" : "replaces"} the {filename} file on{" "}
              <strong>{host}</strong> with what is in the editor
              {restart ? " and restarts the service" : ""}.
            </ConfirmDialog>
          )}
        </div>
      )}
      {msg && <pre>{msg}</pre>}
    </>
  );
}
function MongoQuery({ id }: { id: number }) {
  const [user, setUser] = useState(""),
    [authdb, setAuthdb] = useState("admin"),
    [pw, setPw] = useState(""),
    [hasPw, setHasPw] = useState(false),
    [dbs, setDbs] = useState<string[]>([]),
    [database, setDatabase] = useState(""),
    [query, setQuery] = useState(""),
    [out, setOut] = useState(""),
    [busy, setBusy] = useState(false),
    [needConfirm, setNeedConfirm] = useState(false),
    [bkDir, setBkDir] = useState(""),
    [dumps, setDumps] = useState<string[]>([]),
    [dump, setDump] = useState(""),
    [replace, setReplace] = useState(true),
    [restoreConfirm, setRestoreConfirm] = useState(false);
  async function loadDumps() {
    try {
      const l = await invoke<string[]>("mongo_backup_list", { id });
      setDumps(l);
      setDump((d) => (l.includes(d) ? d : (l[0] ?? "")));
    } catch {
      setDumps([]);
    }
  }
  useEffect(() => {
    invoke<string>("mongo_backup_dir", { id })
      .then(setBkDir)
      .catch(() => setBkDir(""));
    loadDumps();
  }, [id]);
  useEffect(() => {
    Promise.all([
      invoke<string>("setting", { key: `mongo.user.${id}` }),
      invoke<string>("setting", { key: `mongo.authdb.${id}` }),
      invoke<string>("setting", { key: `mongopw.${id}` }),
    ])
      .then(([u, a, p]) => {
        setUser(u);
        if (a) setAuthdb(a);
        setHasPw(!!p);
      })
      .catch((e) => setOut(String(e)));
  }, [id]);
  const creds = { id, user, authdb, password: pw || null };
  async function saveCreds() {
    try {
      await invoke("save_mongo", creds);
      setHasPw(hasPw || !!pw);
      setPw("");
      setOut("Credentials saved.");
    } catch (e) {
      setOut(String(e));
    }
  }
  async function dropPw() {
    try {
      await invoke("clear_mongo_password", { id });
      setHasPw(false);
    } catch (e) {
      setOut(String(e));
    }
  }
  async function load() {
    setBusy(true);
    setOut("");
    try {
      const names = await invoke<string[]>("mongo_databases", creds);
      setDbs(names);
      if (!names.includes(database)) setDatabase(names[0] ?? "");
      if (!names.length) setOut("No databases found.");
    } catch (e) {
      setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function backup() {
    setBusy(true);
    setOut("Backing up… this can take a while for large databases.");
    try {
      setOut(await invoke<string>("mongo_backup", { ...creds, database }));
      await loadDumps();
    } catch (e) {
      setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function restore() {
    if (!restoreConfirm) return setRestoreConfirm(true);
    setRestoreConfirm(false);
    setBusy(true);
    setOut("Restoring… this can take a while for large databases.");
    try {
      setOut(
        await invoke<string>("mongo_restore", {
          ...creds,
          name: dump,
          drop: replace,
        }),
      );
    } catch (e) {
      setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function run(confirm: boolean) {
    setBusy(true);
    setNeedConfirm(false);
    setOut("");
    try {
      setOut(
        (await invoke<string>("mongo_query", {
          ...creds,
          database,
          query,
          confirm,
        })) || "(no output)",
      );
    } catch (e) {
      if (String(e) === "CONFIRM_WRITE") setNeedConfirm(true);
      else setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>Query</h2>
      </div>
      <div className="mq">
        <label>
          MongoDB user
          <input
            autoComplete="off"
            value={user}
            onChange={(e) => setUser(e.target.value)}
          />
        </label>
        <label>
          Password
          <input
            type="password"
            autoComplete="new-password"
            value={pw}
            placeholder={hasPw ? "Saved in Keychain" : ""}
            onChange={(e) => setPw(e.target.value)}
          />
        </label>
        <label>
          Auth database
          <input value={authdb} onChange={(e) => setAuthdb(e.target.value)} />
        </label>
        <div className="row">
          <button disabled={busy} onClick={saveCreds}>
            Save credentials
          </button>
          {hasPw && (
            <button className="link" disabled={busy} onClick={dropPw}>
              Remove saved password
            </button>
          )}
        </div>
        <label>
          Database
          <span className="row">
            <select
              value={database}
              onChange={(e) => setDatabase(e.target.value)}
            >
              {!dbs.length && <option value="">Load databases first</option>}
              {dbs.map((d) => (
                <option key={d}>{d}</option>
              ))}
            </select>
            <button disabled={busy} onClick={load}>
              Load databases
            </button>
          </span>
        </label>
        <label>
          Query (mongosh)
          <textarea
            rows={5}
            spellCheck={false}
            placeholder='db.users.find({ email: "a@b.com" })'
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setNeedConfirm(false);
            }}
          />
        </label>
        <div className="row">
          <button
            className="primary"
            disabled={busy || !database || !query.trim()}
            onClick={() => run(false)}
          >
            <Play size={14} /> {busy ? "Running…" : "Run"}
          </button>
          {!database && <small>Load databases and pick one first.</small>}
          {database && !query.trim() && <small>Enter a query to run.</small>}
        </div>
        <div className="row">
          <button disabled={busy || !database || !bkDir} onClick={backup}>
            Back up database
          </button>
          <small>
            {bkDir
              ? `Saves ${database || "the selected database"} to ${bkDir}/ (a …-mongo folder inside).`
              : "Set a backup folder in a service's Deploy settings first."}
          </small>
        </div>
        <label>
          Restore a backup
          <select
            value={dump}
            onChange={(e) => {
              setDump(e.target.value);
              setRestoreConfirm(false);
            }}
          >
            {!dumps.length && <option value="">No backups yet</option>}
            {dumps.map((d) => (
              <option key={d}>{d}</option>
            ))}
          </select>
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={replace}
            onChange={(e) => {
              setReplace(e.target.checked);
              setRestoreConfirm(false);
            }}
          />
          Replace current data (each collection in the backup is dropped first)
        </label>
        <div className="row">
          <button disabled={busy || !dump} onClick={restore}>
            Restore…
          </button>
        </div>
        {restoreConfirm && (
          <ConfirmDialog
            title="Restore this backup?"
            confirmLabel="Restore"
            onConfirm={restore}
            onCancel={() => setRestoreConfirm(false)}
          >
            This restores <strong>{dump}</strong> to the MongoDB server.{" "}
            {replace
              ? "Each collection in the backup is dropped first, so the current data in it is replaced."
              : "Existing documents are kept; only missing ones are added."}
          </ConfirmDialog>
        )}
      </div>
      {needConfirm && (
        <ConfirmDialog
          title="Run this query?"
          confirmLabel="Run query"
          onConfirm={() => run(true)}
          onCancel={() => setNeedConfirm(false)}
        >
          This query changes data in <strong>{database}</strong>.
          <pre>
            {query.trim().length > 400
              ? query.trim().slice(0, 400) + "…"
              : query.trim()}
          </pre>
        </ConfirmDialog>
      )}
      {out && <OutputBox text={out} />}
    </section>
  );
}
type RemoteEntry = {
  name: string;
  kind: "dir" | "file" | "other";
  size: number;
  mtime: number;
  mode: string;
  link: boolean;
};
type RemoteDir = { path: string; entries: RemoteEntry[]; truncated: boolean };
const joinPath = (dir: string, name: string) =>
  (dir.endsWith("/") ? dir : dir + "/") + name;
const parentPath = (p: string) => p.replace(/\/[^/]+\/?$/, "") || "/";
function fmtSize(n: number) {
  if (n < 1024) return `${n} B`;
  const u = ["KB", "MB", "GB", "TB"];
  let v = n / 1024,
    i = 0;
  while (v >= 1024 && i < u.length - 1) ((v /= 1024), i++);
  return `${v.toFixed(v < 10 ? 1 : 0)} ${u[i]}`;
}
const fmtTime = (s: number) =>
  s
    ? new Date(s * 1000).toLocaleString(undefined, {
        dateStyle: "medium",
        timeStyle: "short",
      })
    : "";
function FileExplorer({ serverId }: { serverId: number }) {
  const [dir, setDir] = useState<RemoteDir | null>(null),
    [pathText, setPathText] = useState(""),
    [loading, setLoading] = useState(false),
    [sel, setSel] = useState<Set<string>>(new Set()),
    [busy, setBusy] = useState(false),
    [status, setStatus] = useState(""),
    [log, setLog] = useState(""),
    [error, setError] = useState(""),
    [dest, setDest] = useState(""),
    [drag, setDrag] = useState(false);
  const destKey = "fs.dest";
  const pathKey = `fs.path.${serverId}`;
  async function load(path: string) {
    setLoading(true);
    setError("");
    try {
      const d = await invoke<RemoteDir>("fs_list", { id: serverId, path });
      setDir(d);
      setPathText(d.path);
      setSel(new Set());
      invoke("save_setting", { key: pathKey, value: d.path }).catch(() => {});
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }
  useEffect(() => {
    invoke<string>("setting", { key: destKey })
      .then(setDest)
      .catch(() => {});
    invoke<string>("setting", { key: pathKey })
      .then((p) => load(p || ""))
      .catch(() => load(""));
  }, [serverId]);
  async function chooseDest(): Promise<string> {
    const v = await open({ directory: true, multiple: false });
    if (typeof v !== "string") return "";
    await invoke("save_setting", { key: destKey, value: v });
    setDest(v);
    return v;
  }
  /** Runs one transfer; asks before replacing something that already exists. */
  async function transfer(
    cmd: string,
    args: Record<string, unknown>,
    name: string,
  ): Promise<string> {
    try {
      return await invoke<string>(cmd, { ...args, overwrite: false });
    } catch (e) {
      const m = String(e);
      if (!m.startsWith("EXISTS:")) throw e;
      const yes = await ask(`"${m.slice(7)}" already exists. Replace it?`, {
        title: "Replace existing item?",
        kind: "warning",
        okLabel: "Replace",
        cancelLabel: "Skip",
      });
      if (!yes) return `Skipped ${name}`;
      return await invoke<string>(cmd, { ...args, overwrite: true });
    }
  }
  async function runAll(
    items: string[],
    verb: string,
    one: (item: string) => Promise<string>,
  ) {
    setBusy(true);
    setLog("");
    const lines: string[] = [];
    for (let i = 0; i < items.length; i++) {
      setStatus(`${verb} ${i + 1} of ${items.length}`);
      try {
        lines.push("✔ " + (await one(items[i])));
      } catch (e) {
        lines.push("✖ " + String(e));
      }
      setLog(lines.join("\n"));
    }
    setStatus("");
    setBusy(false);
  }
  async function download() {
    if (!dir || !sel.size) return;
    const folder = dest || (await chooseDest());
    if (!folder) return;
    await runAll([...sel], "Downloading", (name) =>
      transfer(
        "fs_download",
        { id: serverId, remote: joinPath(dir.path, name), localDir: folder },
        name,
      ),
    );
  }
  async function upload(paths: string[]) {
    if (!dir || !paths.length || busy) return;
    await runAll(paths, "Uploading", (local) =>
      transfer(
        "fs_upload",
        { id: serverId, local, remoteDir: dir.path },
        local.split("/").pop() || local,
      ),
    );
    load(dir.path);
  }
  async function pickUpload(folders: boolean) {
    const v = await open({ directory: folders, multiple: true });
    if (Array.isArray(v)) upload(v);
    else if (typeof v === "string") upload([v]);
  }
  // Drag files from Finder onto the window to upload them into the open folder.
  const uploadRef = useRef(upload);
  uploadRef.current = upload;
  useEffect(() => {
    const offs: Promise<() => void>[] = [
      listen("tauri://drag-enter", () => setDrag(true)),
      listen("tauri://drag-leave", () => setDrag(false)),
      listen<{ paths: string[] }>("tauri://drag-drop", (e) => {
        setDrag(false);
        uploadRef.current(e.payload.paths);
      }),
    ];
    return () => offs.forEach((o) => o.then((f) => f()));
  }, []);
  const rows = [...(dir?.entries ?? [])].sort(
    (a, b) =>
      Number(b.kind === "dir") - Number(a.kind === "dir") ||
      a.name.localeCompare(b.name),
  );
  const toggle = (name: string) =>
    setSel((s) => {
      const n = new Set(s);
      n.has(name) ? n.delete(name) : n.add(name);
      return n;
    });
  const allOn = rows.length > 0 && sel.size === rows.length;
  return (
    <section className={drag ? "files dropping" : "files"}>
      <div className="sectionHead">
        <h2>Server files</h2>
        <span className="row">
          <button disabled={busy || !dir} onClick={() => pickUpload(false)}>
            <Upload size={14} /> Upload files…
          </button>
          <button disabled={busy || !dir} onClick={() => pickUpload(true)}>
            <Upload size={14} /> Upload folder…
          </button>
          <button
            className="primary"
            disabled={busy || !sel.size}
            onClick={download}
          >
            <Download size={14} /> Download{sel.size ? ` (${sel.size})` : ""}
          </button>
        </span>
      </div>
      <form
        className="mq row"
        onSubmit={(e) => {
          e.preventDefault();
          load(pathText.trim());
        }}
      >
        <button
          type="button"
          aria-label="Home folder"
          title="Home folder"
          disabled={loading || busy}
          onClick={() => load("")}
        >
          <House size={14} />
        </button>
        <button
          type="button"
          aria-label="Up one folder"
          title="Up one folder"
          disabled={loading || busy || !dir || dir.path === "/"}
          onClick={() => dir && load(parentPath(dir.path))}
        >
          <ArrowUp size={14} />
        </button>
        <input
          aria-label="Folder path"
          spellCheck={false}
          value={pathText}
          onChange={(e) => setPathText(e.target.value)}
        />
        <button
          type="button"
          aria-label="Refresh"
          title="Refresh"
          disabled={loading || busy}
          onClick={() => load(dir?.path ?? "")}
        >
          <RefreshCw size={14} />
        </button>
      </form>
      <div className="quick">
        <span>Go to</span>
        {["/", "/root", "/home", "/var/www", "/var/log", "/opt", "/etc"].map(
          (p) => (
            <button
              key={p}
              className={dir?.path === p ? "on" : ""}
              disabled={loading || busy}
              onClick={() => load(p)}
            >
              {p}
            </button>
          ),
        )}
      </div>
      <div className="service">
        <FolderOpen size={19} />
        <div className="grow">
          <strong>Download to</strong>
          <small>
            {dest || "Not set, you will be asked on the first download"}
          </small>
        </div>
        <button disabled={busy} onClick={chooseDest}>
          Choose…
        </button>
      </div>
      {error && (
        <p role="alert" className="notice" style={{ margin: 12 }}>
          {error}
        </p>
      )}
      {drag && dir && (
        <div className="dropHint">Drop to upload into {dir.path}</div>
      )}
      <table>
        <thead>
          <tr>
            <th>
              <input
                type="checkbox"
                aria-label="Select all"
                checked={allOn}
                onChange={() =>
                  setSel(allOn ? new Set() : new Set(rows.map((r) => r.name)))
                }
              />
            </th>
            <th>Name</th>
            <th className="num">Size</th>
            <th>Modified</th>
            <th>Permissions</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.name} className={sel.has(r.name) ? "on" : ""}>
              <td>
                <input
                  type="checkbox"
                  aria-label={"Select " + r.name}
                  checked={sel.has(r.name)}
                  onChange={() => toggle(r.name)}
                />
              </td>
              <td>
                {r.kind === "dir" ? (
                  <button
                    className="link name"
                    disabled={busy}
                    onClick={() => dir && load(joinPath(dir.path, r.name))}
                  >
                    <Folder size={15} /> {r.name}
                    {r.link ? " →" : ""}
                  </button>
                ) : (
                  <span className="name">
                    <FileIcon size={15} /> {r.name}
                    {r.link ? " →" : ""}
                  </span>
                )}
              </td>
              <td className="num">{r.kind === "dir" ? "" : fmtSize(r.size)}</td>
              <td>{fmtTime(r.mtime)}</td>
              <td>
                <code>{r.mode}</code>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {dir && !rows.length && <p className="empty">This folder is empty.</p>}
      {loading && !dir && <p className="empty">Loading…</p>}
      {dir?.truncated && (
        <p className="empty">Showing the first 5000 items only.</p>
      )}
      <Progress job="files" busy={busy} />
      {busy && status && (
        <small style={{ padding: "0 18px 12px" }}>{status}</small>
      )}
      {log && <pre>{log}</pre>}
    </section>
  );
}
function ProxySwitch() {
  const [cfg, setCfg] = useState<{ addr: string; on: boolean } | null>(null);
  const [addr, setAddr] = useState("");
  const [editing, setEditing] = useState(false);
  const [msg, setMsg] = useState("");
  useEffect(() => {
    if (!isMac || !("__TAURI_INTERNALS__" in window)) return;
    invoke<{ addr: string; on: boolean }>("proxy_get")
      .then((c) => {
        setCfg(c);
        setAddr(c.addr);
      })
      .catch(() => {});
  }, []);
  if (!cfg) return null;
  async function apply(nextAddr: string, on: boolean) {
    try {
      const c = await invoke<{ addr: string; on: boolean }>("proxy_set", {
        addr: nextAddr,
        on,
      });
      setCfg(c);
      setAddr(c.addr);
      setMsg("");
      setEditing(false);
      window.dispatchEvent(new Event("proxy-changed"));
    } catch (e) {
      setMsg(String(e));
    }
  }
  return (
    <div className="proxy">
      <label
        className="proxyToggle"
        title="Send every server connection (checks, deploy, files, terminal) through a SOCKS5 proxy, such as your VPN"
      >
        <input
          type="checkbox"
          role="switch"
          aria-label="Use proxy"
          checked={cfg.on}
          onChange={(e) => apply(addr, e.target.checked)}
        />
        <span className="track" aria-hidden="true" />
        Use proxy
      </label>
      {editing ? (
        <input
          autoFocus
          spellCheck={false}
          aria-label="Proxy address"
          value={addr}
          onChange={(e) => setAddr(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") apply(addr, cfg.on);
            if (e.key === "Escape") {
              setAddr(cfg.addr);
              setMsg("");
              setEditing(false);
            }
          }}
          onBlur={() => apply(addr, cfg.on)}
        />
      ) : (
        <button
          className="proxyAddr"
          title="Change proxy address"
          onClick={() => setEditing(true)}
        >
          {cfg.addr}
        </button>
      )}
      {msg && (
        <span role="alert" className="proxyMsg">
          {msg}
        </span>
      )}
    </div>
  );
}
function TerminalPane({
  serverId,
  serverName,
  direct,
  active,
}: {
  serverId: number | null;
  serverName: string;
  direct: boolean;
  active: boolean;
}) {
  const serverRef = useRef<number | null>(serverId);
  serverRef.current = serverId;
  const box = useRef<HTMLDivElement>(null);
  const term = useRef<XTerm | null>(null);
  const fit = useRef<FitAddon | null>(null);
  const session = useRef<number | null>(null);
  const started = useRef(false);
  const modeRef = useRef<"none" | "local" | "ssh">("none");
  const startLocalRef = useRef<() => void>(() => {});
  const [mode, setMode] = useState<"none" | "local" | "ssh">("none");
  const [connecting, setConnecting] = useState(false);
  const [remote, setRemote] = useState("");
  const [error, setError] = useState("");
  // Picking another server while connected disconnects first (back to the
  // local shell); the dropdown then points at the new server.
  const lastServer = useRef(serverId);
  useEffect(() => {
    if (lastServer.current === serverId) return;
    lastServer.current = serverId;
    if (modeRef.current === "ssh") startLocalRef.current();
  }, [serverId]);
  // The selected server going direct or proxied changes the local shell too.
  const lastDirect = useRef(direct);
  useEffect(() => {
    if (lastDirect.current === direct) return;
    lastDirect.current = direct;
    if (modeRef.current === "local") startLocalRef.current();
  }, [direct]);
  // Flipping the proxy switch restarts the local shell so it picks it up.
  useEffect(() => {
    const h = () => {
      if (modeRef.current === "local") startLocalRef.current();
    };
    window.addEventListener("proxy-changed", h);
    return () => window.removeEventListener("proxy-changed", h);
  }, []);
  // One xterm instance for the life of this pane.
  useEffect(() => {
    const t = new XTerm({
      cursorBlink: true,
      fontFamily: "ui-monospace, Menlo, monospace",
      fontSize: 13,
      scrollback: 5000,
      theme: {
        background: "#0a111b",
        foreground: "#d3e0ee",
        cursor: "#ffc14e",
      },
    });
    const f = new FitAddon();
    t.loadAddon(f);
    t.open(box.current!);
    term.current = t;
    fit.current = f;
    t.onData((d) => {
      if (session.current !== null)
        invoke("term_write", { id: session.current, data: d }).catch(() => {});
    });
    t.onResize(({ cols, rows }) => {
      if (session.current !== null)
        invoke("term_resize", { id: session.current, cols, rows }).catch(
          () => {},
        );
    });
    const ro = new ResizeObserver(() => {
      if (box.current && box.current.offsetParent) f.fit();
    });
    ro.observe(box.current!);
    const offs = [
      listen<{ id: number; data: string }>("term-data", (e) => {
        if (e.payload.id !== session.current) return;
        const bin = atob(e.payload.data);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        t.write(bytes);
      }),
      listen<number>("term-exit", (e) => {
        if (e.payload !== session.current) return;
        session.current = null;
        const was = modeRef.current;
        modeRef.current = "none";
        setMode("none");
        if (was === "ssh") {
          t.write("\r\n\x1b[2m[connection closed, back to local]\x1b[0m\r\n");
          setTimeout(() => startLocalRef.current(), 0);
        } else {
          t.write("\r\n\x1b[2m[shell closed]\x1b[0m\r\n");
        }
      }),
    ];
    return () => {
      ro.disconnect();
      offs.forEach((o) => o.then((off) => off()));
      if (session.current !== null)
        invoke("term_close", { id: session.current }).catch(() => {});
      session.current = null;
      t.dispose();
    };
  }, []);
  async function open(id: number | null, label: string) {
    const t = term.current;
    if (!t) return;
    setError("");
    setConnecting(true);
    // End whatever is running first, so its exit does not clobber the new one.
    const old = session.current;
    session.current = null;
    if (old !== null) await invoke("term_close", { id: old }).catch(() => {});
    fit.current?.fit();
    if (id !== null) t.reset();
    try {
      const o = await invoke<{ id: number; proxy: string | null }>(
        "term_open",
        {
          id,
          context: serverRef.current,
          cols: t.cols,
          rows: t.rows,
        },
      );
      session.current = o.id;
      setRemote(
        o.proxy ? `${label} · via proxy ${o.proxy}`.replace(/^ · /, "") : label,
      );
      modeRef.current = id === null ? "local" : "ssh";
      setMode(modeRef.current);
      t.focus();
    } catch (e) {
      setError(String(e));
      modeRef.current = "none";
      setMode("none");
      if (id !== null) setTimeout(() => startLocalRef.current(), 0);
    } finally {
      setConnecting(false);
    }
  }
  startLocalRef.current = () => {
    term.current?.reset();
    open(null, "");
  };
  // Start the local shell the first time the page is shown.
  useEffect(() => {
    if (active) {
      fit.current?.fit();
      if (!started.current) {
        started.current = true;
        startLocalRef.current();
      } else if (mode !== "none") {
        term.current?.focus();
      }
    }
  }, [active]);
  return (
    <section>
      <div className="sectionHead">
        <h2>
          {mode === "ssh"
            ? `SSH · ${remote}`
            : mode === "local"
              ? remote
                ? `Local terminal · ${remote}`
                : "Local terminal"
              : "Terminal"}
        </h2>
        <div className="row" style={{ flex: "none", gap: 8 }}>
          {mode === "ssh" ? (
            <button className="danger" onClick={() => startLocalRef.current()}>
              Disconnect
            </button>
          ) : (
            <>
              {mode === "none" && !connecting && (
                <button onClick={() => startLocalRef.current()}>
                  New local shell
                </button>
              )}
              <button
                className="primary"
                disabled={connecting || serverId === null}
                onClick={() => open(serverId, serverName)}
              >
                <Terminal size={14} />
                {connecting
                  ? "Connecting…"
                  : serverId === null
                    ? "Connect"
                    : `Connect to ${serverName}`}
              </button>
            </>
          )}
        </div>
      </div>
      {error && (
        <p role="alert" className="notice" style={{ margin: 12 }}>
          {error}
        </p>
      )}
      <div className="termbox" ref={box} />
    </section>
  );
}
function WinBuild({ release }: { release: string }) {
  const [folder, setFolder] = useState(""),
    [project, setProject] = useState(""),
    [busy, setBusy] = useState(false),
    [result, setResult] = useState<Res | null>(null);
  useEffect(() => {
    invoke<string>("setting", { key: "winBuild" })
      .then((v) => {
        if (v) {
          const b = JSON.parse(v);
          setFolder(b.folder ?? "");
          setProject(b.project ?? "");
        }
      })
      .catch((e) => setResult(bad("Failed", e)));
  }, []);
  async function pick(dir: boolean) {
    try {
      const value = await open(
        dir
          ? { directory: true }
          : { filters: [{ name: "C# project", extensions: ["csproj"] }] },
      );
      if (typeof value !== "string") return;
      const cfg = dir
        ? { folder: value, project: "" }
        : { folder, project: value };
      await invoke("save_setting", {
        key: "winBuild",
        value: JSON.stringify(cfg),
      });
      setFolder(cfg.folder);
      setProject(cfg.project);
      setResult(null);
    } catch (e) {
      setResult(bad("Failed", e));
    }
  }
  async function installer() {
    setBusy(true);
    setResult(null);
    try {
      setResult(
        good(
          "Build succeeded",
          await invoke<string>("build_windows_installer", {
            folder,
            project,
            release: release || null,
          }),
        ),
      );
    } catch (e) {
      setResult(bad("Build failed", e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>Windows app</h2>
        <span>Setup .exe (win-x64)</span>
      </div>
      {(
        [
          [true, "Source folder", folder],
          [false, "Project file (.csproj)", project],
        ] as const
      ).map(([dir, label, value]) => (
        <div className="service" key={label}>
          <FolderOpen size={19} />
          <div className="grow">
            <strong>{label}</strong>
            <small>{value || "Choose a local path"}</small>
          </div>
          <button
            disabled={busy || (!dir && !folder)}
            onClick={() => pick(dir)}
          >
            Choose…
          </button>
        </div>
      ))}
      <div className="foot">
        <button
          className="primary"
          disabled={!project || busy}
          onClick={installer}
        >
          {busy ? "Building… (3–5 min)" : "Build EXE"}
        </button>
      </div>
      <Progress job="win" busy={busy} />
      <ResultBox r={result} />
    </section>
  );
}
function App() {
  const [termOpened, setTermOpened] = useState(false);
  const [list, L] = useState<Server[]>([]),
    [selected, I] = useState<number | null>(null),
    [page, P] = useState<"servers" | "builds" | "files" | "terminal">(
      "servers",
    ),
    [svc, S] = useState<string | null>(null),
    [edit, E] = useState<Server | null>(null),
    [error, F] = useState(""),
    [busy, B] = useState(""),
    [history, H] = useState<[number, string][]>([]);
  const [confirmDel, setConfirmDel] = useState(false),
    [pw, setPw] = useState("");
  const [folder, D] = useState(""),
    [script, T] = useState(""),
    [buildLog, G] = useState<Res | null>(null),
    [release, setRelease] = useState("");
  const [theme, setThemeState] = useState<Theme>(savedTheme);
  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return;
    const follow = () => applyTheme("system");
    darkQuery.addEventListener("change", follow);
    return () => darkQuery.removeEventListener("change", follow);
  }, [theme]);
  function setTheme(t: Theme) {
    try {
      localStorage.setItem(THEME_KEY, t);
    } catch {
      /* storage unavailable: the choice just lasts for this session */
    }
    setThemeState(t);
  }
  const server = list.find((s) => s.id === selected) ?? list[0];
  const id = server?.id ?? null;
  const native =
    typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  useEffect(() => {
    if (!native) {
      F("Open the desktop app to access local profiles.");
      return;
    }
    Promise.all([
      invoke<Server[]>("servers"),
      invoke<string>("setting", { key: "lastServer" }),
      invoke<string>("setting", { key: "macBuild" }),
      invoke<string>("setting", { key: "releaseDir" }),
    ])
      .then(([rows, last, profile, rel]) => {
        setRelease(rel);
        L(rows);
        if (last) I(Number(last));
        if (profile) {
          const b = JSON.parse(profile);
          D(b.folder);
          T(b.script);
        }
      })
      .catch((e) => F(String(e)));
  }, []);
  useEffect(() => {
    if (server?.id)
      invoke<[number, string][]>("history", { id: server.id })
        .then(H)
        .catch((e) => F(String(e)));
  }, [server?.id, busy]);
  function select(id: number) {
    I(id);
    S(null);
    F("");
    invoke("save_setting", { key: "lastServer", value: String(id) }).catch(
      (e) => F(String(e)),
    );
  }
  function closeEdit() {
    setConfirmDel(false);
    setPw("");
    F("");
    E(null);
  }
  async function save() {
    if (!edit) return;
    try {
      const n = await invoke<number>("save_server", {
        server: profileToSave(edit),
        password: pw || null,
      });
      L(await invoke<Server[]>("servers"));
      select(n);
      setPw("");
      E(null);
    } catch (e) {
      F(String(e));
    }
  }
  async function pickKey() {
    try {
      const v = await open({ multiple: false, directory: false });
      if (typeof v === "string" && edit) E({ ...edit, keyFile: v });
    } catch (e) {
      F(String(e));
    }
  }
  async function dropPassword() {
    if (!edit?.id) return;
    try {
      await invoke("clear_password", { id: edit.id });
      L(await invoke<Server[]>("servers"));
      E({ ...edit, hasPassword: false });
    } catch (e) {
      F(String(e));
    }
  }
  async function remove() {
    if (!edit?.id) return;
    try {
      await invoke("delete_server", { id: edit.id });
      const rows = await invoke<Server[]>("servers");
      L(rows);
      I(rows[0]?.id ?? null);
      H([]);
      S(null);
      E(null);
      setConfirmDel(false);
    } catch (e) {
      F(String(e));
    }
  }
  async function pick(dir: boolean) {
    try {
      const value = await open(
        dir
          ? { directory: true }
          : { filters: [{ name: "Shell script", extensions: ["sh"] }] },
      );
      if (typeof value !== "string") return;
      const cfg = dir
        ? { folder: value, script: "" }
        : { folder, script: value };
      await invoke("save_setting", {
        key: "macBuild",
        value: JSON.stringify(cfg),
      });
      D(cfg.folder);
      T(cfg.script);
      G(null);
    } catch (e) {
      F(String(e));
    }
  }
  async function pickRelease() {
    try {
      const v = await open({ directory: true });
      if (typeof v !== "string") return;
      await invoke("save_setting", { key: "releaseDir", value: v });
      setRelease(v);
    } catch (e) {
      F(String(e));
    }
  }
  async function build() {
    B("build");
    G(null);
    try {
      G(
        good(
          "Build succeeded",
          await invoke<string>("build_mac", {
            folder,
            script,
            release: release || null,
          }),
        ),
      );
    } catch (e) {
      G(bad("Build failed", e));
    } finally {
      B("");
    }
  }
  return (
    <div className="shell">
      <aside>
        <div className="brand">
          <svg width="34" height="34" viewBox="0 0 34 34" aria-hidden="true">
            <rect width="34" height="34" rx="9" fill="#2e4058" />
            <rect x="7" y="8" width="20" height="5" rx="2" fill="#4a6385" />
            <rect x="7" y="15" width="20" height="5" rx="2" fill="#4a6385" />
            <rect x="7" y="22" width="20" height="5" rx="2" fill="#4a6385" />
            <circle cx="10.5" cy="10.5" r="1.3" fill="#ffc14e" />
            <circle cx="10.5" cy="17.5" r="1.3" fill="#7cc896" />
            <circle cx="10.5" cy="24.5" r="1.3" fill="#ffc14e" />
          </svg>
          <span>
            Server
            <b>Manager</b>
          </span>
        </div>
        <nav>
          {(
            [
              ["servers", ServerIcon, "Servers"],
              ["files", FolderOpen, "Files"],
              ["terminal", Terminal, "Terminal"],
              ["builds", Package, "Client Builds"],
            ] as const
          ).map(([p, Icon, title]) => (
            <button
              className={page === p ? "selected" : ""}
              key={p}
              onClick={() => {
                P(p);
                if (p === "terminal") setTermOpened(true);
                S(null);
                F("");
              }}
            >
              <Icon size={18} />
              {title}
            </button>
          ))}
        </nav>
        <div className="machine">
          <Monitor size={16} /> Local workspace
        </div>
      </aside>
      <main>
        <header>
          <div className="crumb">
            {page === "servers" ? (
              <>
                <ServerIcon size={16} /> Servers{" "}
                {svc && (
                  <>
                    {" "}
                    <ChevronRight size={14} />
                    {server ? meta(server, svc).name : ""}
                  </>
                )}
              </>
            ) : page === "files" ? (
              <>
                <FolderOpen size={16} /> Files
              </>
            ) : page === "terminal" ? (
              <>
                <Terminal size={16} /> Terminal
              </>
            ) : (
              <>
                <Package size={16} /> Client Builds
              </>
            )}
          </div>
          <ProxySwitch />
          <div className="themes" role="group" aria-label="Theme">
            {(
              [
                ["light", Sun, "Light"],
                ["dark", Moon, "Dark"],
                ["system", Monitor, "Match system"],
              ] as const
            ).map(([t, Icon, label]) => (
              <button
                key={t}
                className={theme === t ? "on" : ""}
                aria-pressed={theme === t}
                title={label}
                aria-label={label}
                onClick={() => setTheme(t)}
              >
                <Icon size={15} />
              </button>
            ))}
          </div>
        </header>
        <article>
          {error && (
            <p role="alert" className="notice">
              {error}
            </p>
          )}
          {page === "servers" && server && (
            <>
              {svc && (
                <button className="link" onClick={() => S(null)}>
                  <ArrowLeft size={15} /> Server overview
                </button>
              )}
              <div className="heading">
                <div>
                  <h1>{svc ? meta(server, svc).name : server.name}</h1>
                  <div className="meta">
                    <MapPin size={15} />
                    {server.region || "Region unspecified"} <span>·</span>{" "}
                    <code>{server.host}</code>
                  </div>
                </div>
                {!svc && (
                  <div className="actions">
                    <select
                      aria-label="Switch server"
                      value={server.id ?? ""}
                      onChange={(e) => select(+e.target.value)}
                    >
                      {list.map((s) => (
                        <option key={s.id} value={s.id!}>
                          {s.name}
                        </option>
                      ))}
                    </select>
                    <button
                      onClick={() => {
                        F("");
                        setPw("");
                        E({ ...blank });
                      }}
                    >
                      <Plus size={15} /> Add server
                    </button>
                  </div>
                )}
              </div>
              <section>
                <div className="sectionHead">
                  <h2>{svc ? "Service" : "Services"}</h2>
                </div>
                {(svc ? [svc] : allKeys(server)).map((t) => {
                  const m = meta(server, t);
                  const Icon = m.Icon;
                  return (
                    <div key={t} className="service">
                      <div className={"tile " + m.kind}>
                        <Icon size={21} />
                      </div>
                      <div className="grow">
                        <strong>{m.name}</strong>
                        <small>{m.detail}</small>
                      </div>
                      {!svc && (
                        <button
                          className="icon"
                          aria-label={"Open " + m.name}
                          onClick={() => S(t)}
                        >
                          <ChevronRight size={17} />
                        </button>
                      )}
                    </div>
                  );
                })}
              </section>
              {svc && meta(server, svc).kind === "postgres" && server.id && (
                <Postgres
                  key={server.id + "-" + svc}
                  id={server.id}
                  service={svc}
                  host={server.host}
                />
              )}
              {svc && meta(server, svc).kind === "redis" && server.id && (
                <RedisSettings
                  key={`redis-${server.id}`}
                  serverId={server.id}
                />
              )}
              {svc && meta(server, svc).kind === "mongo" && server.id && (
                <MongoSettings
                  key={`mongo-${server.id}`}
                  serverId={server.id}
                />
              )}
              {svc && meta(server, svc).kind === "mongo" && server.id && (
                <MongoQuery key={server.id} id={server.id} />
              )}
              {svc &&
                ["backend", "dotnet", "ui", "xray"].includes(
                  meta(server, svc).kind,
                ) &&
                server.id && (
                  <ServiceBuild
                    key={`${server.id}-${svc}`}
                    service={svc}
                    kind={meta(server, svc).kind}
                    serverId={server.id}
                    host={server.host}
                  />
                )}
              {!svc && (
                <section className="ssh">
                  <Terminal size={18} />
                  <div className="grow">
                    <strong>SSH connection</strong>
                    <small>
                      {server.login}@{server.host}
                    </small>
                  </div>
                  <button
                    onClick={() => {
                      F("");
                      setPw("");
                      E(editProfile(server));
                    }}
                  >
                    <Settings2 size={14} /> Edit profile
                  </button>
                </section>
              )}
              <section>
                <div className="sectionHead">
                  <h2>Recent activity</h2>
                  <History size={17} />
                </div>
                {history.length ? (
                  history.map(([ts, msg], i) => (
                    <div className="event" key={i}>
                      <span>{msg}</span>
                      <time>
                        {new Date(ts * 1000).toLocaleTimeString([], {
                          hour: "2-digit",
                          minute: "2-digit",
                        })}
                      </time>
                    </div>
                  ))
                ) : (
                  <p className="empty">
                    Activity for {server.name} will appear here.
                  </p>
                )}
              </section>
            </>
          )}
          {page === "servers" && !server && native && (
            <section>
              <div className="sectionHead">
                <h2>No servers yet</h2>
                <button
                  className="primary"
                  onClick={() => {
                    F("");
                    setPw("");
                    E({ ...blank });
                  }}
                >
                  <Plus size={15} /> Add server
                </button>
              </div>
              <p className="empty">
                Add a server profile to manage its services.
              </p>
            </section>
          )}
          {termOpened && (
            <div style={{ display: page === "terminal" ? "block" : "none" }}>
              <div className="heading">
                <div>
                  <h1>Terminal</h1>
                  <div className="meta">
                    <Terminal size={15} />
                    Runs on this computer. Use Connect to open SSH on a server.
                  </div>
                </div>
                {server?.id && (
                  <div className="actions">
                    <select
                      aria-label="Server to connect to"
                      value={server.id}
                      onChange={(e) => select(+e.target.value)}
                    >
                      {list.map((s) => (
                        <option key={s.id} value={s.id!}>
                          {s.name}
                        </option>
                      ))}
                    </select>
                  </div>
                )}
              </div>
              <TerminalPane
                serverId={server?.id ?? null}
                serverName={server?.name ?? ""}
                direct={!!server?.skipProxy}
                active={page === "terminal"}
              />
            </div>
          )}
          {page === "files" &&
            (server?.id ? (
              <>
                <div className="heading">
                  <div>
                    <h1>Files</h1>
                    <div className="meta">
                      <ServerIcon size={15} /> {server.login}@{server.host}
                    </div>
                  </div>
                  <div className="actions">
                    <select
                      aria-label="Switch server"
                      value={server.id}
                      onChange={(e) => select(+e.target.value)}
                    >
                      {list.map((s) => (
                        <option key={s.id} value={s.id!}>
                          {s.name}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
                <FileExplorer key={server.id} serverId={server.id} />
              </>
            ) : (
              native && (
                <section>
                  <p className="empty" style={{ padding: 19 }}>
                    Add a server on the Servers page first.
                  </p>
                </section>
              )
            ))}
          {page === "builds" && (
            <>
              <div className="heading">
                <div>
                  <h1>Client Builds</h1>
                  <div className="meta">
                    <HardDrive size={15} /> Local packaging
                  </div>
                </div>
              </div>
              <section>
                <div className="sectionHead">
                  <h2>Release folder</h2>
                  <span>both apps</span>
                </div>
                <div className="service">
                  <FolderOpen size={19} />
                  <div className="grow">
                    <strong>Finished installers are copied here</strong>
                    <small>
                      {release ||
                        "Not set: installers stay in each project's own folder"}
                    </small>
                  </div>
                  <button disabled={!!busy} onClick={pickRelease}>
                    Choose…
                  </button>
                </div>
              </section>
              {isMac && (
                <section>
                  <div className="sectionHead">
                    <h2>macOS installer</h2>
                    <span>.dmg</span>
                  </div>
                  {[
                    [true, "Source folder", folder],
                    [false, "Packaging script", script],
                  ].map(([dir, label, value]) => (
                    <div className="service" key={String(label)}>
                      <FolderOpen size={19} />
                      <div className="grow">
                        <strong>{label}</strong>
                        <small>{value || "Choose a local path"}</small>
                      </div>
                      <button
                        disabled={!!busy || (!dir && !folder)}
                        onClick={() => pick(dir === true)}
                      >
                        Choose…
                      </button>
                    </div>
                  ))}
                  <div className="foot">
                    <button
                      className="primary"
                      disabled={!script || !!busy}
                      onClick={build}
                    >
                      {busy === "build" ? "Building…" : "Build DMG"}
                    </button>
                  </div>
                  <Progress job="mac" busy={busy === "build"} />
                  <ResultBox r={buildLog} />
                </section>
              )}
              <WinBuild release={release} />
            </>
          )}
        </article>
      </main>
      {edit && (
        <dialog open>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              save();
            }}
          >
            <div className="dlgHead">
              <h2>{edit.id ? "Edit server" : "Add server"}</h2>
              <button
                type="button"
                className="close"
                aria-label="Close"
                title="Close"
                onClick={closeEdit}
              >
                <X size={16} />
              </button>
            </div>
            <div className="dlgBody">
              {(["name", "region", "host", "login"] as const).map((k, i) => (
                <label key={k}>
                  {["Server name", "Region", "SSH host", "SSH user"][i]}
                  <input
                    required={k !== "region"}
                    value={edit[k]}
                    onChange={(e) => E({ ...edit, [k]: e.target.value })}
                  />
                </label>
              ))}
              <label>
                SSH key file (.pem, optional)
                <span className="row">
                  <input
                    readOnly
                    value={edit.keyFile ?? ""}
                    placeholder="None — uses your default SSH keys"
                    title={edit.keyFile ?? ""}
                  />
                  <button type="button" onClick={pickKey}>
                    Choose…
                  </button>
                  {edit.keyFile && (
                    <button
                      type="button"
                      onClick={() => E({ ...edit, keyFile: null })}
                    >
                      Clear
                    </button>
                  )}
                </span>
              </label>
              <label>
                {edit.keyFile
                  ? "Key passphrase (optional)"
                  : "SSH password (optional)"}
                <input
                  type="password"
                  autoComplete="new-password"
                  value={pw}
                  placeholder={
                    edit.hasPassword
                      ? "Saved in Keychain — leave blank to keep"
                      : edit.keyFile
                        ? "Only if the key has a passphrase"
                        : "Leave blank to use SSH keys"
                  }
                  onChange={(e) => setPw(e.target.value)}
                />
              </label>
              {edit.hasPassword && (
                <button type="button" className="link" onClick={dropPassword}>
                  Remove saved password
                </button>
              )}
              {isMac && (
                <>
                  <label className="check">
                    <input
                      type="checkbox"
                      checked={!!edit.skipProxy}
                      onChange={(e) =>
                        E({ ...edit, skipProxy: e.target.checked })
                      }
                    />
                    Connect directly, never through the proxy
                  </label>
                  <small>
                    Use this for a server that is the VPN itself or is reachable
                    without it. The Use proxy switch does not apply to it.
                  </small>
                </>
              )}
              <fieldset>
                <legend>Services</legend>
                {(edit.custom ?? []).map((c, i) => (
                  <div
                    className="row"
                    key={c.key || "new" + i}
                    style={{ marginBottom: 8 }}
                  >
                    <input
                      aria-label="Service name"
                      readOnly={
                        keys.includes(c.key as Service) && c.key === c.kind
                      }
                      placeholder={
                        c.kind === "other" ? "Service name" : names[c.kind]
                      }
                      value={c.name}
                      onChange={(e) =>
                        E({
                          ...edit,
                          custom: edit.custom!.map((x, j) =>
                            j === i ? { ...x, name: e.target.value } : x,
                          ),
                        })
                      }
                    />
                    <select
                      aria-label="Service type"
                      value={c.kind}
                      onChange={(e) =>
                        E({
                          ...edit,
                          custom: edit.custom!.map((x, j) =>
                            j === i
                              ? {
                                  ...x,
                                  kind: e.target.value as CustomKind,
                                  name: keys.includes(x.key as Service)
                                    ? e.target.value === x.key
                                      ? names[x.key as Service]
                                      : ""
                                    : x.name,
                                }
                              : x,
                          ),
                        })
                      }
                    >
                      {customKinds.map(([k, label]) => (
                        <option
                          key={k}
                          value={k}
                          disabled={
                            ["mongo", "redis"].includes(k) &&
                            edit.custom!.some(
                              (item, index) => index !== i && item.kind === k,
                            )
                          }
                        >
                          {label}
                        </option>
                      ))}
                    </select>
                    <button
                      type="button"
                      aria-label={"Remove " + (c.name || "service")}
                      title="Remove"
                      onClick={() =>
                        E({
                          ...edit,
                          custom: edit.custom!.filter((_, j) => j !== i),
                        })
                      }
                    >
                      ×
                    </button>
                  </div>
                ))}
                <button
                  type="button"
                  onClick={() =>
                    E({
                      ...edit,
                      custom: [
                        ...(edit.custom ?? []),
                        { key: "", name: "", kind: "backend" },
                      ],
                    })
                  }
                >
                  <Plus size={14} /> Add service
                </button>
              </fieldset>
            </div>
            {error && (
              <div className="dlgNote">
                {error && <p role="alert">{error}</p>}
                {edit.keyFile && error.includes("ssh refuses a key file") && (
                  <button
                    type="button"
                    onClick={async () => {
                      try {
                        await invoke("fix_key_permissions", {
                          path: edit.keyFile,
                        });
                        F("");
                        await save();
                      } catch (e) {
                        F(String(e));
                      }
                    }}
                  >
                    Fix permissions and save
                  </button>
                )}
              </div>
            )}
            <div className="foot">
              {edit.id && (
                <button
                  type="button"
                  className="danger"
                  onClick={() => setConfirmDel(true)}
                >
                  Delete server
                </button>
              )}
              <button type="button" onClick={closeEdit}>
                Cancel
              </button>
              <button className="primary">Save profile</button>
            </div>
          </form>
        </dialog>
      )}
      {edit?.id && confirmDel && (
        <ConfirmDialog
          title="Delete this server?"
          confirmLabel="Delete server"
          onConfirm={remove}
          onCancel={() => setConfirmDel(false)}
        >
          This removes <strong>{edit.name || "this server"}</strong> and its
          saved settings and passwords from this app. Nothing on the server
          itself is changed.
        </ConfirmDialog>
      )}
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<App />);

function Postgres({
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
    invoke<string>("setting", { key })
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
      invoke<string[]>("postgres_backups", { id, service, cfg })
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
      await invoke("save_setting", { key, value: JSON.stringify(cfg) });
      if (action === "save") setMsg("Connection settings saved.");
      else {
        setMsg(
          await invoke<string>("postgres_action", {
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
