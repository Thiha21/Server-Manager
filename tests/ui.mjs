import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { chromium } from "playwright-core";

// The native command name is the last segment of its module path.
const rust = await readFile("src-tauri/src/main.rs", "utf8");
const ts = await readFile("src/services/commands.ts", "utf8");
const handlers = rust
  .match(/tauri::generate_handler!\[([^\]]+)\]/)[1]
  .split(",")
  .map((path) => path.trim().split("::").at(-1))
  .filter(Boolean);
const results = ts.match(/interface CommandResults \{([\s\S]*?)\n\}/)[1];
const commands = [...results.matchAll(/^\s*(\w+):/gm)].map((match) => match[1]);
assert.deepEqual(
  handlers.sort(),
  commands.sort(),
  "Native and client commands must match",
);

// Exercise the compiled client without touching the local profile store or opening SSH sessions.
const dist = process.argv[2] ?? "dist";
const browser = await chromium.launch(
  process.env.CHROME_BIN
    ? { executablePath: process.env.CHROME_BIN }
    : { channel: "chrome" },
);
try {
  const page = await browser.newPage({
    viewport: { width: 1040, height: 720 },
  });
  page.setDefaultTimeout(4000);
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.route("**/*", async (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== "http://app.test") return route.abort();
    await route.fulfill({
      path: join(dist, url.pathname === "/" ? "index.html" : url.pathname),
    });
  });
  await page.addInitScript(() => {
    const server = {
      id: 1,
      name: "Test host",
      region: "Local",
      host: "test.invalid",
      login: "user",
      services: ["mongo", "redis", "backend", "ui", "xray"],
      custom: [
        { key: "c1", kind: "postgres", name: "Test DB" },
        { key: "c2", kind: "dotnet", name: "Orders" },
      ],
    };
    const cfg = {
      remote: "/srv/orders",
      manager: "systemd",
      pm2: "orders",
      project: "Orders.csproj",
    };
    window.calls = [];
    window.unexpected = [];
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      async invoke(cmd, args) {
        window.calls.push([cmd, args]);
        switch (cmd) {
          case "servers":
            return [server];
          case "save_server":
            return server.id;
          case "setting":
            return (
              {
                "deploy.1.c2": JSON.stringify(cfg),
                "source.1.c2": "/example/api",
                "source.ui": "/example/web",
                "deploy.1.ui": JSON.stringify({
                  remote: "/srv/web",
                  outdir: "dist",
                }),
              }[args.key] ?? ""
            );
          case "check_publish":
          case "deploy_service":
          case "build_service":
          case "process_action":
            return "Success";
          case "save_setting":
          case "term_resize":
          case "plugin:event|unlisten":
            return;
          case "plugin:event|listen":
            return 1;
          case "proxy_get":
            return { addr: "127.0.0.1:2080", on: false };
          case "history":
          case "mongo_backup_list":
            return [];
          case "mongo_backup_dir":
            return "";
          case "fs_list":
            return { path: "/srv", entries: [], truncated: false };
          case "term_open":
            return { id: 5, proxy: null };
          case "env_read":
            return '{"Example":true}';
          default:
            window.unexpected.push(cmd);
            throw Error("Unexpected command " + cmd);
        }
      },
    };
  });
  const button = (name) => page.getByRole("button", { name, exact: true });
  const heading = (name) =>
    page.getByRole("heading", { name, exact: true }).first().waitFor();
  const calls = (cmd) =>
    page.evaluate(
      (cmd) =>
        window.calls.filter(([key]) => key === cmd).map(([, args]) => args),
      cmd,
    );
  await page.goto("http://app.test/");
  await heading("Test host");
  await button("Edit profile").click();
  assert.equal(await page.getByLabel("Service type").count(), 7);
  await button("Add service").click();
  await page.getByLabel("Service type").last().selectOption("postgres");
  await page.getByLabel("Service name").last().fill("Archive");
  await button("Save profile").click();
  await page.locator("dialog").waitFor({ state: "detached" });
  const [{ server }] = await calls("save_server");
  assert.deepEqual(server.services, [
    "mongo",
    "redis",
    "backend",
    "ui",
    "xray",
  ]);
  assert.deepEqual(
    server.custom.map((c) => c.key),
    ["c1", "c2", ""],
  );
  assert.deepEqual(server.custom[2], {
    name: "Archive",
    kind: "postgres",
    key: "",
  });
  for (const [name, title] of Object.entries({
    MongoDB: "Query",
    Redis: "Redis connection",
    "Node.js API": "Deploy",
    "UI Server": "Local build",
    Xray: "Deploy",
    "Test DB": "Database backups",
    Orders: "appsettings.json",
  })) {
    await button("Open " + name).click();
    await heading(title);
    if (name === "UI Server") {
      await button("Build release").click();
      await page.waitForFunction(() =>
        window.calls.some(([cmd]) => cmd === "build_service"),
      );
      assert.deepEqual(await calls("build_service"), [
        { folder: "/example/web" },
      ]);
      await button("Build & deploy").click();
      await button("Cancel").click();
      assert.equal((await calls("deploy_service")).length, 0);
      await button("Build & deploy").click();
      await button("Deploy").click();
      await page.waitForFunction(() =>
        window.calls.some(([cmd]) => cmd === "deploy_service"),
      );
      assert.deepEqual(await calls("deploy_service"), [
        { id: 1, service: "ui", folder: "/example/web" },
      ]);
      const cfg = (await calls("save_setting")).find(
        (s) => s.key === "deploy.1.ui",
      );
      assert.equal(JSON.parse(cfg.value).outdir, "dist");
    }
    if (name === "Orders") {
      await button("Build release").click();
      await page.waitForFunction(() =>
        window.calls.some(([cmd]) => cmd === "check_publish"),
      );
      assert.deepEqual(await calls("check_publish"), [
        {
          folder: "/example/api",
          project: "Orders.csproj",
          runtime: "linux-x64",
          standalone: false,
        },
      ]);
      await button("Status").click();
      assert.deepEqual(await calls("process_action"), [
        { id: 1, service: "c2", action: "status" },
      ]);
      await button("Load appsettings.json").click();
      await button("Reveal and edit settings").click();
      assert.equal(
        await page.locator("textarea").last().inputValue(),
        '{"Example":true}',
      );
      await page.locator("textarea").last().fill("{");
      await button("Save to server").click();
      assert.equal((await calls("env_write")).length, 0);
    }
    await button("Server overview").click();
  }
  await button("Files").click();
  await heading("Server files");
  await page.waitForFunction(() =>
    window.calls.some(([cmd]) => cmd === "fs_list"),
  );
  await button("Terminal").click();
  await heading("Local terminal");
  await button("Client Builds").click();
  await heading("Windows app");
  await button("Terminal").click();
  await heading("Local terminal");
  assert.equal((await calls("term_open")).length, 1);
  assert.equal((await calls("term_close")).length, 0);
  assert.deepEqual(await page.evaluate(() => window.unexpected), []);
  assert.deepEqual(errors, []);
  console.log(
    "Passed: profile round trip, seven services, configuration, files, builds and terminal persistence.",
  );
} catch (e) {
  console.error(e);
  process.exitCode = 1;
} finally {
  await browser.close();
}
