# Server Manager 0.2.0

Choose **Edit profile → Services → Add service**. Select the service type from the dropdown and optionally enter a name. Add separate rows for additional APIs, sites or PostgreSQL connections. Existing Node.js profiles default to PM2.

## .NET backend

1. Choose a local source folder and enter the API project path relative to it, such as `src/Orders/Orders.csproj`. Install the SDK required by the project on your Mac.
2. Pick the Linux architecture. Use musl for Alpine. Enable **Include the .NET runtime** for a self-contained build. Otherwise the server needs the matching ASP.NET Core runtime. **Build release** checks a temporary Release publish without uploading.
3. Enter the exact remote directory, such as `/opt/orders`. Set the service manager and the existing PM2 process or systemd unit. The SSH account must be able to write there and manage that process without interactive prompts. For PM2, use the account that owns the process.
4. Save deploy settings. Use **Status** to check the service and **Logs** to review recent output. Check that the service starts the correct DLL or executable and uses the deployment directory as its working directory.
5. Set the filename to `appsettings.json` or `appsettings.Production.json`, save settings, then load and reveal the file. Use strict JSON without comments or trailing commas. Save creates a sibling backup before replacement. A new file is private to the SSH user. Verify access for the service account. Handle files and local backups as sensitive data.
6. Back up the current remote folder before updates. **Build & deploy** publishes to a fresh temporary folder, uploads directly into the remote folder, and restarts the service. Deploy and restore skip appsettings JSON files and .env files. Neither removes obsolete files. Check status, logs and your application endpoint after deployment. Rollback is manual via **Restore**. Database migrations are separate.

## PostgreSQL

Use an empty container field for native installations. For Docker, enter the running container name and its internal port. The host is relative to the machine or container running PostgreSQL tools. A blank host uses the local socket. Configure authentication there using local authentication or a .pgpass file readable only by that account. No database password is saved in Server Manager.

**Check and list databases** runs psql against the selected database. Enter the exact database to back up, choose a private local directory, then use **Back up now**. The app streams a pg_dump custom archive over SSH. Backups are grouped by server ID, service key and database.

**Restore copy** requires createdb privileges, pg_restore and a new database name. Restore only trusted archives. Ownership and grants are omitted. Existing databases stay in place. A failed restore can leave an empty new database. Review permissions and validate the restored copy before changing any application connection string.
