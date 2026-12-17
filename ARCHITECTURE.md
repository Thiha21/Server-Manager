# Server Manager development

Run `npm ci` and `npm run tauri dev` from the project root with the Rust toolchain installed. The native development app uses the same profile database and Keychain as the installed app. Use the isolated UI tests for changes that would otherwise touch a real server.

## Where changes belong

| Area | Files |
| --- | --- |
| Startup and navigation | `src/main.tsx` applies the theme and mounts React. `src/App.tsx` owns navigation, server selection and page lifetime. |
| Profiles | `src/features/servers/profiles.ts` converts between editor rows and saved profiles. Keep existing service keys stable when editing names. |
| Deployments | `src/features/deployment/useDeploySettings.ts` loads and saves settings. `ServiceBuild.tsx` coordinates builds, backups and confirmations. `EnvEditor.tsx` handles the two configuration formats. |
| Shared UI | `src/components/`, `src/hooks/`, `src/types/` and `src/styles/`. Import styles in cascade order in `src/style.css`. |
| Native calls | `src/services/commands.ts` maps command names to return types. Register each handler in `src-tauri/src/main.rs`. |
| Server connections | Rust modules `ssh`, `credentials`, `proxy` and `process` handle connections, credentials, routing and subprocess I/O. |
| Persistence | Rust modules `storage` and `servers` manage SQLite, history and profiles. |
| Operations | Rust modules `database/`, `deployment/`, `builds`, `files` and `terminal` implement their respective feature areas. |

Keep the terminal mounted after its first visit so switching pages preserves the shell. Keep the local build state in the app-level hook so navigating away during a build preserves its result.

## Verification

- `npm run test:ui` builds the client and runs it in headless Chrome with simulated Tauri responses. Set `CHROME_BIN` to use another Chromium executable. The tests check the command registry, profile round trips, service screens, deployment confirmation, configuration editing, file listing and terminal lifetime.
- `cargo test --locked --manifest-path src-tauri/Cargo.toml` runs the standard Rust tests.
- `npm run tauri build -- --bundles app` packages the macOS application using the configured local signing identity.

The two optional integration tests need a .NET 10 SDK and a disposable PostgreSQL 16 container. Run this from the project root in Bash. The database test creates a table and restores a separate database. Never point it at a working database.

```bash
(
  set -e
  export SERVER_MANAGER_PG_TEST_CONTAINER="server-manager-test-$$"
  docker run --rm -d --network none --name "$SERVER_MANAGER_PG_TEST_CONTAINER" \
    -e POSTGRES_HOST_AUTH_METHOD=trust postgres:16
  trap 'docker stop "$SERVER_MANAGER_PG_TEST_CONTAINER" >/dev/null' EXIT
  for i in {1..30}; do
    docker exec "$SERVER_MANAGER_PG_TEST_CONTAINER" pg_isready -h 127.0.0.1 -U postgres && break
    sleep 1
  done
  cargo test --locked --manifest-path src-tauri/Cargo.toml -- --include-ignored
)
```
