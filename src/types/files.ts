export type RemoteEntry = {
  name: string;
  kind: "dir" | "file" | "other";
  size: number;
  mtime: number;
  mode: string;
  link: boolean;
};
export type RemoteDir = {
  path: string;
  entries: RemoteEntry[];
  truncated: boolean;
};
