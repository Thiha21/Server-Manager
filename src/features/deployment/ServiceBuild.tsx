import { useState, useEffect } from "react";
import { ask, open } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import type { Kind } from "../../types/server";
import { useDeploySettings } from "./useDeploySettings";
import { Res, good, bad, ResultBox } from "../../components/ResultBox";
import { Progress } from "../../components/Progress";
import { ConfirmDialog } from "../../components/ConfirmDialog";
import { EnvEditor } from "./EnvEditor";
import { request } from "../../services/commands";

export function ServiceBuild({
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
  const [res, setRes] = useState<Res | null>(null),
    [busy, setBusy] = useState(false),
    [confirm, setConfirm] = useState(false),
    [backups, setBackups] = useState<string[]>([]),
    [pick, setPick] = useState(""),
    [backupTick, setBackupTick] = useState(0),
    [restoreConfirm, setRestoreConfirm] = useState(false);
  const { cfg, setCfg, folder, saveSource, persist, configKey, controlsReady } =
    useDeploySettings(serverId, service, kind, setRes);
  const isUi = kind === "ui",
    net = kind === "dotnet";

  const [processResult, setProcessResult] = useState("");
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
        await request("process_action", {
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
  async function saveCfg() {
    try {
      await persist();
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
    request("backup_list", {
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
  async function runDeployment(
    success: string,
    failure: string,
    operation: () => Promise<string>,
  ) {
    setBusy(true);
    setRes(null);
    try {
      await persist();
      setRes(good(success, await operation()));
    } catch (e) {
      setRes(bad(failure, e));
    } finally {
      setBusy(false);
    }
  }
  async function restore() {
    if (!restoreConfirm) return setRestoreConfirm(true);
    setRestoreConfirm(false);
    await runDeployment("Restore succeeded", "Restore failed", () =>
      request("restore_service", { id: serverId, service, name: pick }),
    );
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
    await runDeployment("Backup saved", "Backup failed", async () => {
      const result = await request("backup_service", { id: serverId, service });
      setBackupTick((t) => t + 1);
      return result;
    });
  }
  async function deploy() {
    if (!confirm) return setConfirm(true);
    setConfirm(false);
    await runDeployment("Deploy succeeded", "Deploy failed", () =>
      request("deploy_service", { id: serverId, service, folder }),
    );
  }
  async function choose() {
    try {
      const f = await open({ directory: true });
      if (typeof f === "string") {
        await saveSource(f);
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
            ? await request("check_publish", {
                folder,
                project: cfg.project,
                runtime: cfg.runtime,
                standalone: cfg.standalone,
              })
            : await request("build_service", { folder }),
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
        (controlsReady ? (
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
