import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test as base } from "@playwright/test";

export const program =
  process.env.MOUNTLI_PROGRAM ?? join(process.env.CARGO_TARGET_DIR ?? "target", "debug", "mountli");

type Fixtures = {
  /** The address that the program prints, with the secret. */
  address: string;
  examples: boolean;
};

export const test = base.extend<Fixtures>({
  examples: [true, { option: true }],
  address: async ({ examples }, use) => {
    const dir = mkdtempSync(join(tmpdir(), "mountli-"));
    const source = examples ? ["--examples"] : ["--dir", dir, "--no-folders"];
    const { address, stop } = await serve(dir, ["--port", "0", ...source]);
    try {
      await use(address);
    } finally {
      await stop();
      rmSync(dir, { recursive: true, force: true });
    }
  },
});

/** Starts Mountli with these arguments and waits until it says where it is. */
export async function serve(dir: string, more: string[]) {
  const server = spawn(program, ["serve", ...more], {
    // Never the safe of the person who runs the tests.
    env: { ...process.env, MOUNTLI_KEY_FILE: join(dir, "vault.key") },
    stdio: ["ignore", "pipe", "inherit"],
  });
  const ended = new Promise((resolve) => server.once("exit", resolve));
  const stop = () => {
    server.kill();
    return ended;
  };
  return { address: await printed(server), stop };
}

function printed(server: ChildProcess): Promise<string> {
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.once("exit", (code) => reject(new Error(`${program} ended with ${code} before it was ready`)));
    createInterface({ input: server.stdout! }).on("line", (line) => {
      const address = line.match(/https?:\S+/)?.[0];
      if (address) resolve(address);
    });
  });
}

export { expect } from "@playwright/test";
