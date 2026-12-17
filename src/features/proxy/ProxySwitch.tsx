import { useState, useEffect } from "react";
import { isMac } from "../../utils/platform";
import { request } from "../../services/commands";

export function ProxySwitch() {
  const [cfg, setCfg] = useState<{ addr: string; on: boolean } | null>(null);
  const [addr, setAddr] = useState("");
  const [editing, setEditing] = useState(false);
  const [msg, setMsg] = useState("");
  useEffect(() => {
    if (!isMac || !("__TAURI_INTERNALS__" in window)) return;
    request("proxy_get")
      .then((c) => {
        setCfg(c);
        setAddr(c.addr);
      })
      .catch(() => {});
  }, []);
  if (!cfg) return null;
  async function apply(nextAddr: string, on: boolean) {
    try {
      const c = await request("proxy_set", {
        addr: nextAddr,
        on,
      });
      setCfg(c);
      setAddr(c.addr);
      setMsg("");
      setEditing(false);
      window.dispatchEvent(new Event("proxy-changed"));
    } catch (e) {
      setMsg(String(e));
    }
  }
  return (
    <div className="proxy">
      <label
        className="proxyToggle"
        title="Send every server connection (checks, deploy, files, terminal) through a SOCKS5 proxy, such as your VPN"
      >
        <input
          type="checkbox"
          role="switch"
          aria-label="Use proxy"
          checked={cfg.on}
          onChange={(e) => apply(addr, e.target.checked)}
        />
        <span className="track" aria-hidden="true" />
        Use proxy
      </label>
      {editing ? (
        <input
          autoFocus
          spellCheck={false}
          aria-label="Proxy address"
          value={addr}
          onChange={(e) => setAddr(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") apply(addr, cfg.on);
            if (e.key === "Escape") {
              setAddr(cfg.addr);
              setMsg("");
              setEditing(false);
            }
          }}
          onBlur={() => apply(addr, cfg.on)}
        />
      ) : (
        <button
          className="proxyAddr"
          title="Change proxy address"
          onClick={() => setEditing(true)}
        >
          {cfg.addr}
        </button>
      )}
      {msg && (
        <span role="alert" className="proxyMsg">
          {msg}
        </span>
      )}
    </div>
  );
}
