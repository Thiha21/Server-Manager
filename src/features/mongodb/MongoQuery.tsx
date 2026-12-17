import { useState, useEffect } from "react";
import { Play } from "lucide-react";
import { OutputBox } from "../../components/OutputBox";
import { ConfirmDialog } from "../../components/ConfirmDialog";
import { request } from "../../services/commands";

export function MongoQuery({ id }: { id: number }) {
  const [user, setUser] = useState(""),
    [authdb, setAuthdb] = useState("admin"),
    [pw, setPw] = useState(""),
    [hasPw, setHasPw] = useState(false),
    [dbs, setDbs] = useState<string[]>([]),
    [database, setDatabase] = useState(""),
    [query, setQuery] = useState(""),
    [out, setOut] = useState(""),
    [busy, setBusy] = useState(false),
    [needConfirm, setNeedConfirm] = useState(false),
    [bkDir, setBkDir] = useState(""),
    [dumps, setDumps] = useState<string[]>([]),
    [dump, setDump] = useState(""),
    [replace, setReplace] = useState(true),
    [restoreConfirm, setRestoreConfirm] = useState(false);
  async function loadDumps() {
    try {
      const l = await request("mongo_backup_list", { id });
      setDumps(l);
      setDump((d) => (l.includes(d) ? d : (l[0] ?? "")));
    } catch {
      setDumps([]);
    }
  }
  useEffect(() => {
    request("mongo_backup_dir", { id })
      .then(setBkDir)
      .catch(() => setBkDir(""));
    loadDumps();
  }, [id]);
  useEffect(() => {
    Promise.all([
      request("setting", { key: `mongo.user.${id}` }),
      request("setting", { key: `mongo.authdb.${id}` }),
      request("setting", { key: `mongopw.${id}` }),
    ])
      .then(([u, a, p]) => {
        setUser(u);
        if (a) setAuthdb(a);
        setHasPw(!!p);
      })
      .catch((e) => setOut(String(e)));
  }, [id]);
  const creds = { id, user, authdb, password: pw || null };
  async function saveCreds() {
    try {
      await request("save_mongo", creds);
      setHasPw(hasPw || !!pw);
      setPw("");
      setOut("Credentials saved.");
    } catch (e) {
      setOut(String(e));
    }
  }
  async function dropPw() {
    try {
      await request("clear_mongo_password", { id });
      setHasPw(false);
    } catch (e) {
      setOut(String(e));
    }
  }
  async function load() {
    setBusy(true);
    setOut("");
    try {
      const names = await request("mongo_databases", creds);
      setDbs(names);
      if (!names.includes(database)) setDatabase(names[0] ?? "");
      if (!names.length) setOut("No databases found.");
    } catch (e) {
      setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function backup() {
    setBusy(true);
    setOut("Backing up… this can take a while for large databases.");
    try {
      setOut(await request("mongo_backup", { ...creds, database }));
      await loadDumps();
    } catch (e) {
      setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function restore() {
    if (!restoreConfirm) return setRestoreConfirm(true);
    setRestoreConfirm(false);
    setBusy(true);
    setOut("Restoring… this can take a while for large databases.");
    try {
      setOut(
        await request("mongo_restore", {
          ...creds,
          name: dump,
          drop: replace,
        }),
      );
    } catch (e) {
      setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  async function run(confirm: boolean) {
    setBusy(true);
    setNeedConfirm(false);
    setOut("");
    try {
      setOut(
        (await request("mongo_query", {
          ...creds,
          database,
          query,
          confirm,
        })) || "(no output)",
      );
    } catch (e) {
      if (String(e) === "CONFIRM_WRITE") setNeedConfirm(true);
      else setOut(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section>
      <div className="sectionHead">
        <h2>Query</h2>
      </div>
      <div className="mq">
        <label>
          MongoDB user
          <input
            autoComplete="off"
            value={user}
            onChange={(e) => setUser(e.target.value)}
          />
        </label>
        <label>
          Password
          <input
            type="password"
            autoComplete="new-password"
            value={pw}
            placeholder={hasPw ? "Saved in Keychain" : ""}
            onChange={(e) => setPw(e.target.value)}
          />
        </label>
        <label>
          Auth database
          <input value={authdb} onChange={(e) => setAuthdb(e.target.value)} />
        </label>
        <div className="row">
          <button disabled={busy} onClick={saveCreds}>
            Save credentials
          </button>
          {hasPw && (
            <button className="link" disabled={busy} onClick={dropPw}>
              Remove saved password
            </button>
          )}
        </div>
        <label>
          Database
          <span className="row">
            <select
              value={database}
              onChange={(e) => setDatabase(e.target.value)}
            >
              {!dbs.length && <option value="">Load databases first</option>}
              {dbs.map((d) => (
                <option key={d}>{d}</option>
              ))}
            </select>
            <button disabled={busy} onClick={load}>
              Load databases
            </button>
          </span>
        </label>
        <label>
          Query (mongosh)
          <textarea
            rows={5}
            spellCheck={false}
            placeholder='db.users.find({ email: "a@b.com" })'
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setNeedConfirm(false);
            }}
          />
        </label>
        <div className="row">
          <button
            className="primary"
            disabled={busy || !database || !query.trim()}
            onClick={() => run(false)}
          >
            <Play size={14} /> {busy ? "Running…" : "Run"}
          </button>
          {!database && <small>Load databases and pick one first.</small>}
          {database && !query.trim() && <small>Enter a query to run.</small>}
        </div>
        <div className="row">
          <button disabled={busy || !database || !bkDir} onClick={backup}>
            Back up database
          </button>
          <small>
            {bkDir
              ? `Saves ${database || "the selected database"} to ${bkDir}/ (a …-mongo folder inside).`
              : "Set a backup folder in a service's Deploy settings first."}
          </small>
        </div>
        <label>
          Restore a backup
          <select
            value={dump}
            onChange={(e) => {
              setDump(e.target.value);
              setRestoreConfirm(false);
            }}
          >
            {!dumps.length && <option value="">No backups yet</option>}
            {dumps.map((d) => (
              <option key={d}>{d}</option>
            ))}
          </select>
        </label>
        <label className="check">
          <input
            type="checkbox"
            checked={replace}
            onChange={(e) => {
              setReplace(e.target.checked);
              setRestoreConfirm(false);
            }}
          />
          Replace current data (each collection in the backup is dropped first)
        </label>
        <div className="row">
          <button disabled={busy || !dump} onClick={restore}>
            Restore…
          </button>
        </div>
        {restoreConfirm && (
          <ConfirmDialog
            title="Restore this backup?"
            confirmLabel="Restore"
            onConfirm={restore}
            onCancel={() => setRestoreConfirm(false)}
          >
            This restores <strong>{dump}</strong> to the MongoDB server.{" "}
            {replace
              ? "Each collection in the backup is dropped first, so the current data in it is replaced."
              : "Existing documents are kept; only missing ones are added."}
          </ConfirmDialog>
        )}
      </div>
      {needConfirm && (
        <ConfirmDialog
          title="Run this query?"
          confirmLabel="Run query"
          onConfirm={() => run(true)}
          onCancel={() => setNeedConfirm(false)}
        >
          This query changes data in <strong>{database}</strong>.
          <pre>
            {query.trim().length > 400
              ? query.trim().slice(0, 400) + "…"
              : query.trim()}
          </pre>
        </ConfirmDialog>
      )}
      {out && <OutputBox text={out} />}
    </section>
  );
}
