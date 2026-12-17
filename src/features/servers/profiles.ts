import {
  Database,
  Network,
  Layers,
  HardDrive,
  Globe,
  MemoryStick,
} from "lucide-react";
import type {
  Server,
  Service,
  Kind,
  Custom,
  CustomKind,
} from "../../types/server";

export const names = {
  mongo: "MongoDB",
  redis: "Redis",
  postgres: "PostgreSQL",
  dotnet: ".NET backend",
  backend: "Node.js API",
  ui: "UI Server",
  xray: "Xray",
};
const icons = {
  mongo: Database,
  postgres: Database,
  dotnet: Layers,
  redis: MemoryStick,
  backend: Layers,
  ui: Globe,
  xray: Network,
};
const details = {
  mongo: "Database and replica set",
  postgres: "PostgreSQL databases and backups",
  dotnet: ".NET API · Release publish and appsettings",
  redis: "In-memory cache and queue",
  backend: "Application API and scheduler",
  ui: "Web frontend (static files)",
  xray: "VPN core and management agent",
};
export const customKinds: [CustomKind, string][] = [
  ["mongo", names.mongo],
  ["postgres", names.postgres],
  ["redis", names.redis],
  ["backend", names.backend],
  ["dotnet", names.dotnet],
  ["ui", names.ui],
  ["xray", names.xray],
  ["other", "Other (listed only)"],
];
const customDetails = { ...details, other: "Custom service" };
const customIcons = { ...icons, other: HardDrive };
/** Name, kind, icon and description of a built-in or custom service. */
export function meta(server: Server, key: string) {
  const c = server.custom?.find((x) => x.key === key);
  if (c)
    return {
      name: c.name,
      kind: c.kind as Kind,
      Icon: customIcons[c.kind],
      detail: customDetails[c.kind],
    };
  const k = key as Service;
  return {
    name: names[k],
    kind: k as Kind,
    Icon: icons[k],
    detail: details[k],
  };
}
export const allKeys = (s: Server): string[] => [
  ...s.services,
  ...(s.custom ?? []).map((c) => c.key),
];
export const keys: Service[] = [
  "mongo",
  "postgres",
  "redis",
  "backend",
  "dotnet",
  "ui",
  "xray",
];
export const blank: Server = {
  id: null,
  name: "",
  region: "",
  host: "",
  login: "root",
  services: [],
  custom: [],
};
// Edit built-in and named services together while retaining stored deployment keys.
export function editProfile(server: Server): Server {
  return {
    ...server,
    custom: [
      ...server.services.map((kind) => ({
        key: kind,
        kind,
        name: names[kind],
      })),
      ...(server.custom ?? []),
    ],
  };
}
export function profileToSave(edit: Server): Server {
  const services: Service[] = [];
  const custom: Custom[] = [];
  for (const row of edit.custom ?? []) {
    if (row.key === row.kind && row.kind !== "other") {
      services.push(row.kind);
    } else {
      custom.push({
        ...row,
        name:
          row.name.trim() || (row.kind === "other" ? "Other" : names[row.kind]),
      });
    }
  }
  return { ...edit, services, custom };
}
