import { useState, useEffect } from "react";
import { request } from "../../services/commands";

export function MongoSettings({ serverId }: { serverId: number }) {
  const key = `check.${serverId}.mongo`;
  const [cfg, setCfg] = useState({ mode: "docker", container: "" });
  const [msg, setMsg] = useState("");
  useEffect(() => {
    request("setting", { key })
      .then((v) => v && setCfg((c) => ({ ...c, ...JSON.parse(v) })))
      .catch((e) => setMsg(String(e)));
  }, [key]);
  async function save() {
    try {
      await request("save_setting", { key, value: JSON.stringify(cfg) });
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
