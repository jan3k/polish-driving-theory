import { spawn } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs/promises";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { backup, DatabaseSync } from "node:sqlite";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

export const root = fileURLToPath(new URL("../../", import.meta.url));

export async function withFixture(options, run) {
  const source = path.resolve(options.data ?? process.env.PRAWKO_DATA ?? path.join(root, "data"));
  const target = await fs.mkdtemp(path.join(os.tmpdir(), "driving-theory-test-"));
  let db, server, stopped;
  async function stop() {
    if (server && server.exitCode === null && server.signalCode === null) server.kill();
    if (stopped) await stopped;
    server = undefined;
  }
  try {
    const original = new DatabaseSync(path.join(source, "prawko.sqlite"), { readOnly: true });
    const copy = path.join(target, "prawko.sqlite");
    try {
      await backup(original, copy);
    } finally {
      original.close();
    }
    db = new DatabaseSync(copy);
    for (const { file } of db.prepare("SELECT DISTINCT path AS file FROM asset_versions WHERE path IS NOT NULL AND path != ''").all()) {
      const filePath = path.resolve(target, file);
      if (!filePath.startsWith(target + path.sep)) throw new Error("Invalid media path: " + file);
      const old = path.join(source, file);
      await fs.mkdir(path.dirname(filePath), { recursive: true });
      try {
        await fs.link(old, filePath);
      } catch (error) {
        if (error.code === "EXDEV") await fs.copyFile(old, filePath);
        else if (error.code !== "ENOENT") throw error;
      }
    }
    for (const name of ["source-check.json", "import-report.json", "media-report.json"]) {
      await fs.copyFile(path.join(source, name), path.join(target, name)).catch(error => {
        if (error.code !== "ENOENT") throw error;
      });
    }
    const web = path.join(target, "test-ui-shell");
    await fs.cp(path.join(root, "web"), web, { recursive: true });
    const socket = net.createServer();
    socket.listen(0, "127.0.0.1");
    await once(socket, "listening");
    const { port } = socket.address();
    await new Promise(resolve => socket.close(resolve));
    const url = "http://127.0.0.1:" + port;
    const env = { ...process.env, PRAWKO_WEB: web, PRAWKO_DATA: target };
    delete env.PRAWKO_ADMIN_TOKEN;
    async function start() {
      const binary = options["server-bin"] ?? process.env.PRAWKO_TEST_BIN ?? path.join(root, "target/debug/prawko");
      server = spawn(binary, ["--host", "127.0.0.1", "--port", String(port)], { cwd: root, env, stdio: ["ignore", "ignore", "inherit"] });
      stopped = once(server, "close");
      for (let i = 0; i < 120; i++) {
        if (server.exitCode !== null) break;
        try {
          if ((await (await fetch(url + "/api/health")).json()).ok) return;
        } catch { }
        await delay(100);
      }
      throw new Error("Test HTTP server failed to start");
    }
    await start();
    await run({ url, target, db, web, start, stop });
  } finally {
    await stop();
    db?.close();
    await fs.rm(target, { recursive: true, force: true });
  }
}
