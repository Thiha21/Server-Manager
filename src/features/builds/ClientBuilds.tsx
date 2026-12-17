import { FolderOpen, HardDrive } from "lucide-react";
import { isMac } from "../../utils/platform";
import { Res, ResultBox } from "../../components/ResultBox";
import { Progress } from "../../components/Progress";
import { WinBuild } from "./WinBuild";

export function ClientBuilds({
  folder,
  script,
  release,
  buildLog,
  busy,
  pick,
  pickRelease,
  build,
}: {
  folder: string;
  script: string;
  release: string;
  buildLog: Res | null;
  busy: string;
  pick: (dir: boolean) => void;
  pickRelease: () => void;
  build: () => void;
}) {
  return (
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
  );
}
