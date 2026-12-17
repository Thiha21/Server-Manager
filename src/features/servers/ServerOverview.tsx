import {
  ChevronRight,
  Plus,
  MapPin,
  Terminal,
  Settings2,
  ArrowLeft,
  History,
} from "lucide-react";
import type { Server } from "../../types/server";
import { meta, allKeys, blank, editProfile } from "./profiles";
import { ServiceBuild } from "../deployment/ServiceBuild";
import { MongoSettings } from "../mongodb/MongoSettings";
import { RedisSettings } from "../redis/RedisSettings";
import { MongoQuery } from "../mongodb/MongoQuery";
import { Postgres } from "../postgresql/Postgres";

export function ServerOverview({
  server,
  list,
  svc,
  select,
  onService,
  onEdit,
  history,
}: {
  server: Server;
  list: Server[];
  svc: string | null;
  select: (id: number) => void;
  onService: (key: string | null) => void;
  onEdit: (profile: Server) => void;
  history: [number, string][];
}) {
  return (
    <>
      {svc && (
        <button className="link" onClick={() => onService(null)}>
          <ArrowLeft size={15} /> Server overview
        </button>
      )}
      <div className="heading">
        <div>
          <h1>{svc ? meta(server, svc).name : server.name}</h1>
          <div className="meta">
            <MapPin size={15} />
            {server.region || "Region unspecified"} <span>·</span>{" "}
            <code>{server.host}</code>
          </div>
        </div>
        {!svc && (
          <div className="actions">
            <select
              aria-label="Switch server"
              value={server.id ?? ""}
              onChange={(e) => select(+e.target.value)}
            >
              {list.map((s) => (
                <option key={s.id} value={s.id!}>
                  {s.name}
                </option>
              ))}
            </select>
            <button
              onClick={() => {
                onEdit({ ...blank });
              }}
            >
              <Plus size={15} /> Add server
            </button>
          </div>
        )}
      </div>
      <section>
        <div className="sectionHead">
          <h2>{svc ? "Service" : "Services"}</h2>
        </div>
        {(svc ? [svc] : allKeys(server)).map((t) => {
          const m = meta(server, t);
          const Icon = m.Icon;
          return (
            <div key={t} className="service">
              <div className={"tile " + m.kind}>
                <Icon size={21} />
              </div>
              <div className="grow">
                <strong>{m.name}</strong>
                <small>{m.detail}</small>
              </div>
              {!svc && (
                <button
                  className="icon"
                  aria-label={"Open " + m.name}
                  onClick={() => onService(t)}
                >
                  <ChevronRight size={17} />
                </button>
              )}
            </div>
          );
        })}
      </section>
      {svc && meta(server, svc).kind === "postgres" && server.id && (
        <Postgres
          key={server.id + "-" + svc}
          id={server.id}
          service={svc}
          host={server.host}
        />
      )}
      {svc && meta(server, svc).kind === "redis" && server.id && (
        <RedisSettings key={`redis-${server.id}`} serverId={server.id} />
      )}
      {svc && meta(server, svc).kind === "mongo" && server.id && (
        <MongoSettings key={`mongo-${server.id}`} serverId={server.id} />
      )}
      {svc && meta(server, svc).kind === "mongo" && server.id && (
        <MongoQuery key={server.id} id={server.id} />
      )}
      {svc &&
        ["backend", "dotnet", "ui", "xray"].includes(meta(server, svc).kind) &&
        server.id && (
          <ServiceBuild
            key={`${server.id}-${svc}`}
            service={svc}
            kind={meta(server, svc).kind}
            serverId={server.id}
            host={server.host}
          />
        )}
      {!svc && (
        <section className="ssh">
          <Terminal size={18} />
          <div className="grow">
            <strong>SSH connection</strong>
            <small>
              {server.login}@{server.host}
            </small>
          </div>
          <button
            onClick={() => {
              onEdit(editProfile(server));
            }}
          >
            <Settings2 size={14} /> Edit profile
          </button>
        </section>
      )}
      <section>
        <div className="sectionHead">
          <h2>Recent activity</h2>
          <History size={17} />
        </div>
        {history.length ? (
          history.map(([ts, msg], i) => (
            <div className="event" key={i}>
              <span>{msg}</span>
              <time>
                {new Date(ts * 1000).toLocaleTimeString([], {
                  hour: "2-digit",
                  minute: "2-digit",
                })}
              </time>
            </div>
          ))
        ) : (
          <p className="empty">Activity for {server.name} will appear here.</p>
        )}
      </section>
    </>
  );
}
