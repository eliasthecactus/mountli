// Starts the real app and waits until its window has shown the first page. Needs a build with the interface in it:
// cargo build -p mountli-app --features tauri/custom-protocol

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const suffix = process.platform === "win32" ? ".exe" : "";
const program = process.argv[2] ?? join(process.env.CARGO_TARGET_DIR ?? "target", "debug", `mountli-app${suffix}`);
const dir = mkdtempSync(join(tmpdir(), "mountli-"));
const seconds = 60;

const app = spawn(program, { env: { ...process.env, MOUNTLI_DIR: dir, MOUNTLI_LOG: "info" } });
const ended = new Promise((resolve) => app.once("exit", resolve));
let output = "";
const problem = await new Promise((resolve) => {
  app.once("error", (error) => resolve(error.message));
  app.once("exit", (code) => resolve(`it ended with ${code}`));
  setTimeout(() => resolve(`nothing appeared within ${seconds} seconds`), seconds * 1000).unref();
  for (const stream of [app.stdout, app.stderr]) {
    stream.on("data", (data) => {
      output += data;
      if (output.includes("interface ready")) resolve(null);
    });
  }
});
const stored = existsSync(join(dir, "mountli.db"));
app.kill();
await ended;
rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });

if (problem || !stored) {
  console.error(`The app does not start: ${problem ?? "it has no database"}\n${output}`);
  process.exit(1);
}
console.log("The app starts, shows its first page and has a database.");
process.exit(0);
