import { useState, useEffect } from "react";
import {
  Server as ServerIcon,
  Package,
  ChevronRight,
  Plus,
  Terminal,
  FolderOpen,
  Monitor,
  Sun,
  Moon,
} from "lucide-react";
import type { Server } from "./types/server";
import { meta, blank } from "./features/servers/profiles";
import { useTheme } from "./hooks/useTheme";
import { FileExplorer } from "./features/files/FileExplorer";
import { ProxySwitch } from "./features/proxy/ProxySwitch";
import { TerminalPane } from "./features/terminal/TerminalPane";
import { Sidebar, type Page } from "./components/Sidebar";
import { ServerDialog } from "./features/servers/ServerDialog";
import { ServerOverview } from "./features/servers/ServerOverview";
import { ClientBuilds } from "./features/builds/ClientBuilds";
import { useClientBuilds } from "./features/builds/useClientBuilds";
import { request } from "./services/commands";

export function App() {
  const [termOpened, setTermOpened] = useState(false);
  const [list, setServers] = useState<Server[]>([]),
    [selected, setSelected] = useState<number | null>(null),
    [page, setPage] = useState<Page>("servers"),
    [svc, setService] = useState<string | null>(null),
    [edit, setEdit] = useState<Server | null>(null),
    [error, setError] = useState(""),
    [history, setHistory] = useState<[number, string][]>([]);
  const { theme, setTheme } = useTheme();
  const { controls, loadBuildSettings } = useClientBuilds(setError);
  function openProfile(profile: Server) {
    setError("");
    setEdit(profile);
  }
  const server = list.find((s) => s.id === selected) ?? list[0];

  const native =
    typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  useEffect(() => {
    if (!native) {
      setError("Open the desktop app to access local profiles.");
      return;
    }
    Promise.all([
      request("servers"),
      request("setting", { key: "lastServer" }),
      request("setting", { key: "macBuild" }),
      request("setting", { key: "releaseDir" }),
    ])
      .then(([rows, last, profile, rel]) => {
        setServers(rows);
        if (last) setSelected(Number(last));
        loadBuildSettings(profile, rel);
      })
      .catch((e) => setError(String(e)));
  }, []);
  useEffect(() => {
    if (server?.id)
      request("history", { id: server.id })
        .then(setHistory)
        .catch((e) => setError(String(e)));
  }, [server?.id, controls.busy]);
  function select(id: number) {
    setSelected(id);
    setService(null);
    setError("");
    request("save_setting", { key: "lastServer", value: String(id) }).catch(
      (e) => setError(String(e)),
    );
  }
  return (
    <div className="shell">
      <Sidebar
        page={page}
        onNavigate={(p) => {
          setPage(p);
          if (p === "terminal") setTermOpened(true);
          setService(null);
          setError("");
        }}
      />
      <main>
        <header>
          <div className="crumb">
            {page === "servers" ? (
              <>
                <ServerIcon size={16} /> Servers{" "}
                {svc && (
                  <>
                    {" "}
                    <ChevronRight size={14} />
                    {server ? meta(server, svc).name : ""}
                  </>
                )}
              </>
            ) : page === "files" ? (
              <>
                <FolderOpen size={16} /> Files
              </>
            ) : page === "terminal" ? (
              <>
                <Terminal size={16} /> Terminal
              </>
            ) : (
              <>
                <Package size={16} /> Client Builds
              </>
            )}
          </div>
          <ProxySwitch />
          <div className="themes" role="group" aria-label="Theme">
            {(
              [
                ["light", Sun, "Light"],
                ["dark", Moon, "Dark"],
                ["system", Monitor, "Match system"],
              ] as const
            ).map(([t, Icon, label]) => (
              <button
                key={t}
                className={theme === t ? "on" : ""}
                aria-pressed={theme === t}
                title={label}
                aria-label={label}
                onClick={() => setTheme(t)}
              >
                <Icon size={15} />
              </button>
            ))}
          </div>
        </header>
        <article>
          {error && (
            <p role="alert" className="notice">
              {error}
            </p>
          )}
          {page === "servers" && server && (
            <ServerOverview
              server={server}
              list={list}
              svc={svc}
              select={select}
              onService={setService}
              onEdit={openProfile}
              history={history}
            />
          )}
          {page === "servers" && !server && native && (
            <section>
              <div className="sectionHead">
                <h2>No servers yet</h2>
                <button
                  className="primary"
                  onClick={() => {
                    openProfile({ ...blank });
                  }}
                >
                  <Plus size={15} /> Add server
                </button>
              </div>
              <p className="empty">
                Add a server profile to manage its services.
              </p>
            </section>
          )}
          {termOpened && (
            <div style={{ display: page === "terminal" ? "block" : "none" }}>
              <div className="heading">
                <div>
                  <h1>Terminal</h1>
                  <div className="meta">
                    <Terminal size={15} />
                    Runs on this computer. Use Connect to open SSH on a server.
                  </div>
                </div>
                {server?.id && (
                  <div className="actions">
                    <select
                      aria-label="Server to connect to"
                      value={server.id}
                      onChange={(e) => select(+e.target.value)}
                    >
                      {list.map((s) => (
                        <option key={s.id} value={s.id!}>
                          {s.name}
                        </option>
                      ))}
                    </select>
                  </div>
                )}
              </div>
              <TerminalPane
                serverId={server?.id ?? null}
                serverName={server?.name ?? ""}
                direct={!!server?.skipProxy}
                active={page === "terminal"}
              />
            </div>
          )}
          {page === "files" &&
            (server?.id ? (
              <>
                <div className="heading">
                  <div>
                    <h1>Files</h1>
                    <div className="meta">
                      <ServerIcon size={15} /> {server.login}@{server.host}
                    </div>
                  </div>
                  <div className="actions">
                    <select
                      aria-label="Switch server"
                      value={server.id}
                      onChange={(e) => select(+e.target.value)}
                    >
                      {list.map((s) => (
                        <option key={s.id} value={s.id!}>
                          {s.name}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
                <FileExplorer key={server.id} serverId={server.id} />
              </>
            ) : (
              native && (
                <section>
                  <p className="empty" style={{ padding: 19 }}>
                    Add a server on the Servers page first.
                  </p>
                </section>
              )
            ))}
          {page === "builds" && <ClientBuilds {...controls} />}
        </article>
      </main>
      {edit && (
        <ServerDialog
          initial={edit}
          error={error}
          setError={setError}
          onClose={() => setEdit(null)}
          onRefresh={setServers}
          onSaved={(id) => {
            select(id);
            setEdit(null);
          }}
          onDeleted={(rows) => {
            setServers(rows);
            setSelected(rows[0]?.id ?? null);
            setHistory([]);
            setService(null);
            setEdit(null);
          }}
        />
      )}{" "}
    </div>
  );
}
