import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Res, good, bad } from "../../components/ResultBox";
import { request } from "../../services/commands";

export function useClientBuilds(setError: (message: string) => void) {
  const [busy, setBusy] = useState("");
  const [folder, setFolder] = useState(""),
    [script, setScript] = useState(""),
    [buildLog, setBuildLog] = useState<Res | null>(null),
    [release, setRelease] = useState("");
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
      await request("save_setting", {
        key: "macBuild",
        value: JSON.stringify(cfg),
      });
      setFolder(cfg.folder);
      setScript(cfg.script);
      setBuildLog(null);
    } catch (e) {
      setError(String(e));
    }
  }
  async function pickRelease() {
    try {
      const v = await open({ directory: true });
      if (typeof v !== "string") return;
      await request("save_setting", { key: "releaseDir", value: v });
      setRelease(v);
    } catch (e) {
      setError(String(e));
    }
  }
  async function build() {
    setBusy("build");
    setBuildLog(null);
    try {
      setBuildLog(
        good(
          "Build succeeded",
          await request("build_mac", {
            folder,
            script,
            release: release || null,
          }),
        ),
      );
    } catch (e) {
      setBuildLog(bad("Build failed", e));
    } finally {
      setBusy("");
    }
  }

  function loadBuildSettings(profile: string, releaseDir: string) {
    setRelease(releaseDir);
    if (profile) {
      const b = JSON.parse(profile);
      setFolder(b.folder);
      setScript(b.script);
    }
  }
  return {
    loadBuildSettings,
    controls: {
      folder,
      script,
      release,
      buildLog,
      busy,
      pick,
      pickRelease,
      build,
    },
  };
}
