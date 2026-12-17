export type Service =
  "postgres" | "dotnet" | "mongo" | "redis" | "backend" | "xray" | "ui";
export type Kind = Service | CustomKind;
export type CustomKind = Service | "other";
export type Custom = { key: string; name: string; kind: CustomKind };
export type Server = {
  id: number | null;
  name: string;
  region: string;
  host: string;
  login: string;
  services: Service[];
  hasPassword?: boolean;
  keyFile?: string | null;
  custom?: Custom[];
  skipProxy?: boolean;
};
