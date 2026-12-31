// The interface in a normal browser, with the real engine behind it. Changes to the interface show up at once.
// Arguments go to the engine: `npm run web -- --examples`

import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

const port = process.env.MOUNTLI_PORT ?? "8717";
const shell = process.platform === "win32";
const running = [];
const start = (command, args, stdio) => {
  const child = spawn(command, args, { stdio, shell, env: { ...process.env, MOUNTLI_PORT: port } });
  child.on("exit", (code) => stop(code));
  running.push(child);
  return child;
};

function stop(code) {
  for (const child of running) child.kill();
  process.exit(code ?? 0);
}
process.on("SIGINT", () => stop(0));

const given = process.argv.slice(2);
const engine = start(
  "cargo",
  ["run", "-q", "-p", "mountli", "--", "serve", "--port", port, ...given],
  ["inherit", "pipe", "inherit"],
);
for await (const line of createInterface({ input: engine.stdout })) {
  const secret = line.match(/#([0-9a-f]{64})/)?.[1];
  if (!secret) continue;
  start("npx", ["vite", "--open", `/#${secret}`], "inherit");
  break;
}
