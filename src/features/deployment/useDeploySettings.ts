import { useState, useEffect } from "react";
import type { Kind, Service } from "../../types/server";
import { keys } from "../servers/profiles";
import { bad, type Res } from "../../components/ResultBox";
import { request } from "../../services/commands";

function defaults(kind: Kind) {
  return {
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
  };
}

// Only these fields affect the controls and the file currently open in the editor.
function editorKey(cfg: ReturnType<typeof defaults>) {
  return JSON.stringify([
    cfg.remote,
    cfg.envpath,
    cfg.manager,
    cfg.pm2,
    cfg.settings,
  ]);
}

export function useDeploySettings(
  serverId: number,
  service: string,
  kind: Kind,
  setRes: (value: Res) => void,
) {
  const [cfg, setCfg] = useState(() => defaults(kind));
  const [saved, setSaved] = useState("");
  const [folder, setFolder] = useState("");
  // Keep older built-in source keys. Named services and .NET are scoped by server.
  const key =
    service !== "dotnet" && keys.includes(service as Service)
      ? "source." + service
      : `source.${serverId}.${service}`;
  const dkey = `deploy.${serverId}.${service}`;

  const configKey = editorKey(cfg);
  useEffect(() => {
    let live = true;
    request("setting", { key: dkey })
      .then((raw) => {
        if (!raw || !live) return;
        const initial = { ...defaults(kind), ...JSON.parse(raw) };
        setCfg(initial);
        setSaved(editorKey(initial));
      })
      .catch((e) => {
        if (live) setRes(bad("Failed", e));
      });
    return () => {
      live = false;
    };
  }, [dkey, kind, setRes]);
  useEffect(() => {
    let live = true;
    request("setting", { key })
      .then((path) => {
        if (live) setFolder(path);
      })
      .catch((e) => {
        if (live) setRes(bad("Failed", e));
      });
    return () => {
      live = false;
    };
  }, [key, setRes]);

  async function saveSource(path: string) {
    await request("save_setting", { key, value: path });
    setFolder(path);
  }
  async function persist() {
    // Only static sites accept a custom reload command.
    const value = JSON.stringify(
      kind === "ui" ? { ...cfg, pm2: "" } : { ...cfg, restart: "" },
    );
    await request("save_setting", { key: dkey, value });
    setSaved(configKey);
  }
  return {
    cfg,
    setCfg,
    folder,
    saveSource,
    persist,
    configKey,
    controlsReady: saved === configKey,
  };
}
