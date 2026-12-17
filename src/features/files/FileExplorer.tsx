import { useState, useRef, useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { ask, open } from "@tauri-apps/plugin-dialog";
import {
  RefreshCw,
  FolderOpen,
  File as FileIcon,
  Folder,
  Upload,
  Download,
  ArrowUp,
  House,
} from "lucide-react";
import { Progress } from "../../components/Progress";
import type { RemoteDir } from "../../types/files";
import { request } from "../../services/commands";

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
export function FileExplorer({ serverId }: { serverId: number }) {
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
      const d = await request("fs_list", { id: serverId, path });
      setDir(d);
      setPathText(d.path);
      setSel(new Set());
      request("save_setting", { key: pathKey, value: d.path }).catch(() => {});
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }
  useEffect(() => {
    request("setting", { key: destKey })
      .then(setDest)
      .catch(() => {});
    request("setting", { key: pathKey })
      .then((p) => load(p || ""))
      .catch(() => load(""));
  }, [serverId]);
  async function chooseDest(): Promise<string> {
    const v = await open({ directory: true, multiple: false });
    if (typeof v !== "string") return "";
    await request("save_setting", { key: destKey, value: v });
    setDest(v);
    return v;
  }
  /** Runs one transfer; asks before replacing something that already exists. */
  async function transfer(
    cmd: "fs_download" | "fs_upload",
    args: Record<string, unknown>,
    name: string,
  ): Promise<string> {
    try {
      return await request(cmd, { ...args, overwrite: false });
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
      return await request(cmd, { ...args, overwrite: true });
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
