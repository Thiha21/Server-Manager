import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Plus, X } from "lucide-react";
import type { Server, Service, CustomKind } from "../../types/server";
import { names, customKinds, keys, profileToSave } from "./profiles";
import { isMac } from "../../utils/platform";
import { ConfirmDialog } from "../../components/ConfirmDialog";
import { request } from "../../services/commands";

export function ServerDialog({
  initial,
  onClose,
  onSaved,
  onDeleted,
  onRefresh,
  error,
  setError,
}: {
  initial: Server;
  onClose: () => void;
  onSaved: (id: number) => void;
  onDeleted: (rows: Server[]) => void;
  onRefresh: (rows: Server[]) => void;
  error: string;
  setError: (message: string) => void;
}) {
  const [edit, setEdit] = useState(initial);
  const [confirmDel, setConfirmDel] = useState(false),
    [pw, setPw] = useState("");
  function closeEdit() {
    setError("");
    onClose();
  }
  async function save() {
    if (!edit) return;
    try {
      const n = await request("save_server", {
        server: profileToSave(edit),
        password: pw || null,
      });
      onRefresh(await request("servers"));
      onSaved(n);
    } catch (e) {
      setError(String(e));
    }
  }
  async function pickKey() {
    try {
      const v = await open({ multiple: false, directory: false });
      if (typeof v === "string" && edit) setEdit({ ...edit, keyFile: v });
    } catch (e) {
      setError(String(e));
    }
  }
  async function dropPassword() {
    if (!edit?.id) return;
    try {
      await request("clear_password", { id: edit.id });
      onRefresh(await request("servers"));
      setEdit({ ...edit, hasPassword: false });
    } catch (e) {
      setError(String(e));
    }
  }
  async function remove() {
    if (!edit?.id) return;
    try {
      await request("delete_server", { id: edit.id });
      const rows = await request("servers");
      onDeleted(rows);
    } catch (e) {
      setError(String(e));
    }
  }
  return (
    <>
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
                  onChange={(e) => setEdit({ ...edit, [k]: e.target.value })}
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
                    onClick={() => setEdit({ ...edit, keyFile: null })}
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
                      setEdit({ ...edit, skipProxy: e.target.checked })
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
                      setEdit({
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
                      setEdit({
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
                      setEdit({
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
                  setEdit({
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
                      await request("fix_key_permissions", {
                        path: edit.keyFile,
                      });
                      setError("");
                      await save();
                    } catch (e) {
                      setError(String(e));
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
    </>
  );
}
