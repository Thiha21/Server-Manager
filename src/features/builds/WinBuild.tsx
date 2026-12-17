import { useState, useEffect } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { FolderOpen } from "lucide-react";
import { Res, good, bad, ResultBox } from "../../components/ResultBox";
import { Progress } from "../../components/Progress";
import { request } from "../../services/commands";

export function WinBuild({ release }: { release: string }) {
  const [folder, setFolder] = useState(""),
    [project, setProject] = useState(""),
    [busy, setBusy] = useState(false),
    [result, setResult] = useState<Res | null>(null);
  useEffect(() => {
    request("setting", { key: "winBuild" })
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
      await request("save_setting", {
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
          await request("build_windows_installer", {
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
