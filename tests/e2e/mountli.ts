import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test as base } from "@playwright/test";

const program = process.env.MOUNTLI_PROGRAM ?? join(process.env.CARGO_TARGET_DIR ?? "target", "debug", "mountli");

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
    const server = spawn(program, ["serve", "--port", "0", ...source], {
      // Never the safe of the person who runs the tests.
      env: { ...process.env, MOUNTLI_KEY_FILE: join(dir, "vault.key") },
      stdio: ["ignore", "pipe", "inherit"],
    });
    try {
      await use(await printed(server));
    } finally {
      const ended = new Promise((resolve) => server.once("exit", resolve));
      server.kill();
      await ended;
      rmSync(dir, { recursive: true, force: true });
    }
  },
});

function printed(server: ChildProcess): Promise<string> {
  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.once("exit", (code) => reject(new Error(`${program} ended with ${code} before it was ready`)));
    createInterface({ input: server.stdout! }).on("line", (line) => {
      const address = line.match(/http:\S+/)?.[0];
      if (address) resolve(address);
    });
  });
}

export { expect } from "@playwright/test";
