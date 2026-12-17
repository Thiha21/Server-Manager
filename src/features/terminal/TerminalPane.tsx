import { useState, useRef, useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { Terminal } from "lucide-react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { request } from "../../services/commands";

export function TerminalPane({
  serverId,
  serverName,
  direct,
  active,
}: {
  serverId: number | null;
  serverName: string;
  direct: boolean;
  active: boolean;
}) {
  const serverRef = useRef<number | null>(serverId);
  serverRef.current = serverId;
  const box = useRef<HTMLDivElement>(null);
  const term = useRef<XTerm | null>(null);
  const fit = useRef<FitAddon | null>(null);
  const session = useRef<number | null>(null);
  const started = useRef(false);
  const modeRef = useRef<"none" | "local" | "ssh">("none");
  const startLocalRef = useRef<() => void>(() => {});
  const [mode, setMode] = useState<"none" | "local" | "ssh">("none");
  const [connecting, setConnecting] = useState(false);
  const [remote, setRemote] = useState("");
  const [error, setError] = useState("");
  // Picking another server while connected disconnects first (back to the
  // local shell); the dropdown then points at the new server.
  const lastServer = useRef(serverId);
  useEffect(() => {
    if (lastServer.current === serverId) return;
    lastServer.current = serverId;
    if (modeRef.current === "ssh") startLocalRef.current();
  }, [serverId]);
  // The selected server going direct or proxied changes the local shell too.
  const lastDirect = useRef(direct);
  useEffect(() => {
    if (lastDirect.current === direct) return;
    lastDirect.current = direct;
    if (modeRef.current === "local") startLocalRef.current();
  }, [direct]);
  // Flipping the proxy switch restarts the local shell so it picks it up.
  useEffect(() => {
    const h = () => {
      if (modeRef.current === "local") startLocalRef.current();
    };
    window.addEventListener("proxy-changed", h);
    return () => window.removeEventListener("proxy-changed", h);
  }, []);
  // One xterm instance for the life of this pane.
  useEffect(() => {
    const t = new XTerm({
      cursorBlink: true,
      fontFamily: "ui-monospace, Menlo, monospace",
      fontSize: 13,
      scrollback: 5000,
      theme: {
        background: "#0a111b",
        foreground: "#d3e0ee",
        cursor: "#ffc14e",
      },
    });
    const f = new FitAddon();
    t.loadAddon(f);
    t.open(box.current!);
    term.current = t;
    fit.current = f;
    t.onData((d) => {
      if (session.current !== null)
        request("term_write", { id: session.current, data: d }).catch(() => {});
    });
    t.onResize(({ cols, rows }) => {
      if (session.current !== null)
        request("term_resize", { id: session.current, cols, rows }).catch(
          () => {},
        );
    });
    const ro = new ResizeObserver(() => {
      if (box.current && box.current.offsetParent) f.fit();
    });
    ro.observe(box.current!);
    const offs = [
      listen<{ id: number; data: string }>("term-data", (e) => {
        if (e.payload.id !== session.current) return;
        const bin = atob(e.payload.data);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        t.write(bytes);
      }),
      listen<number>("term-exit", (e) => {
        if (e.payload !== session.current) return;
        session.current = null;
        const was = modeRef.current;
        modeRef.current = "none";
        setMode("none");
        if (was === "ssh") {
          t.write("\r\n\x1b[2m[connection closed, back to local]\x1b[0m\r\n");
          setTimeout(() => startLocalRef.current(), 0);
        } else {
          t.write("\r\n\x1b[2m[shell closed]\x1b[0m\r\n");
        }
      }),
    ];
    return () => {
      ro.disconnect();
      offs.forEach((o) => o.then((off) => off()));
      if (session.current !== null)
        request("term_close", { id: session.current }).catch(() => {});
      session.current = null;
      t.dispose();
    };
  }, []);
  async function open(id: number | null, label: string) {
    const t = term.current;
    if (!t) return;
    setError("");
    setConnecting(true);
    // End whatever is running first, so its exit does not clobber the new one.
    const old = session.current;
    session.current = null;
    if (old !== null) await request("term_close", { id: old }).catch(() => {});
    fit.current?.fit();
    if (id !== null) t.reset();
    try {
      const o = await request("term_open", {
        id,
        context: serverRef.current,
        cols: t.cols,
        rows: t.rows,
      });
      session.current = o.id;
      setRemote(
        o.proxy ? `${label} · via proxy ${o.proxy}`.replace(/^ · /, "") : label,
      );
      modeRef.current = id === null ? "local" : "ssh";
      setMode(modeRef.current);
      t.focus();
    } catch (e) {
      setError(String(e));
      modeRef.current = "none";
      setMode("none");
      if (id !== null) setTimeout(() => startLocalRef.current(), 0);
    } finally {
      setConnecting(false);
    }
  }
  startLocalRef.current = () => {
    term.current?.reset();
    open(null, "");
  };
  // Start the local shell the first time the page is shown.
  useEffect(() => {
    if (active) {
      fit.current?.fit();
      if (!started.current) {
        started.current = true;
        startLocalRef.current();
      } else if (mode !== "none") {
        term.current?.focus();
      }
    }
  }, [active]);
  return (
    <section>
      <div className="sectionHead">
        <h2>
          {mode === "ssh"
            ? `SSH · ${remote}`
            : mode === "local"
              ? remote
                ? `Local terminal · ${remote}`
                : "Local terminal"
              : "Terminal"}
        </h2>
        <div className="row" style={{ flex: "none", gap: 8 }}>
          {mode === "ssh" ? (
            <button className="danger" onClick={() => startLocalRef.current()}>
              Disconnect
            </button>
          ) : (
            <>
              {mode === "none" && !connecting && (
                <button onClick={() => startLocalRef.current()}>
                  New local shell
                </button>
              )}
              <button
                className="primary"
                disabled={connecting || serverId === null}
                onClick={() => open(serverId, serverName)}
              >
                <Terminal size={14} />
                {connecting
                  ? "Connecting…"
                  : serverId === null
                    ? "Connect"
                    : `Connect to ${serverName}`}
              </button>
            </>
          )}
        </div>
      </div>
      {error && (
        <p role="alert" className="notice" style={{ margin: 12 }}>
          {error}
        </p>
      )}
      <div className="termbox" ref={box} />
    </section>
  );
}
