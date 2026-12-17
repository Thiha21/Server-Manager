import { useState } from "react";
import { ConfirmDialog } from "../../components/ConfirmDialog";
import { request } from "../../services/commands";

export function EnvEditor({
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
      const t = await request("env_read", { id: serverId, service });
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
        await request("env_write", {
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
