import type { Server } from "../types/server";
import type { RemoteDir } from "../types/files";

import { invoke, type InvokeArgs } from "@tauri-apps/api/core";
interface CommandResults {
  backup_list: string[];
  backup_service: string;
  build_mac: string;
  build_service: string;
  build_windows_installer: string;
  check_publish: string;
  clear_mongo_password: void;
  clear_password: void;
  delete_server: void;
  deploy_service: string;
  env_read: string;
  env_write: string;
  fix_key_permissions: void;
  fs_download: string;
  fs_list: RemoteDir;
  fs_upload: string;
  history: [number, string][];
  mongo_backup: string;
  mongo_backup_dir: string;
  mongo_backup_list: string[];
  mongo_databases: string[];
  mongo_query: string;
  mongo_restore: string;
  postgres_action: string;
  postgres_backups: string[];
  process_action: string;
  proxy_get: { addr: string; on: boolean };
  proxy_set: { addr: string; on: boolean };
  redis_check: string;
  redis_forget: void;
  redis_save: string;
  restore_service: string;
  save_mongo: void;
  save_server: number;
  save_setting: void;
  servers: Server[];
  setting: string;
  term_close: void;
  term_open: { id: number; proxy: string | null };
  term_resize: void;
  term_write: void;
}
export function request<K extends keyof CommandResults>(
  command: K,
  args?: InvokeArgs,
) {
  return invoke<CommandResults[K]>(command, args);
}
