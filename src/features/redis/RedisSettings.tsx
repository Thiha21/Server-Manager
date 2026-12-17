import { useState, useEffect } from "react";
import { Res, good, bad, ResultBox } from "../../components/ResultBox";
import { request } from "../../services/commands";

export function RedisSettings({ serverId }: { serverId: number }) {
  const shownKey = `redis.shown.${serverId}`;
  const [url, setUrl] = useState(""),
    [shown, setShown] = useState(""),
    [busy, setBusy] = useState(false),
    [msg, setMsg] = useState(""),
    [res, setRes] = useState<Res | null>(null);
  useEffect(() => {
    request("setting", { key: shownKey })
      .then((v) => {
        setUrl(v);
        setShown(v);
      })
      .catch((e) => setMsg(String(e)));
  }, [shownKey]);
  async function save() {
    try {
      const v = await request("redis_save", { id: serverId, url });
      setUrl(v);
      setShown(v);
      setMsg("Saved. A password is kept in the Keychain.");
    } catch (e) {
      setMsg(String(e));
    }
  }
  async function forget() {
    try {
      await request("redis_forget", { id: serverId });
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
          await request("redis_check", {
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
