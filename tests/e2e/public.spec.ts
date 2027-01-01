// For other devices: a public address with HTTPS and a password.

import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { test as base, expect, program, serve } from "./mountli";

const password = "a long enough password";

const freePort = () =>
  new Promise<number>((resolve) => {
    const server = createServer().listen(0, "127.0.0.1", () => {
      const { port } = server.address() as { port: number };
      server.close(() => resolve(port));
    });
  });

const test = base.extend<{ dir: string; address: string }>({
  // biome-ignore lint/correctness/noEmptyPattern: Playwright wants it like this
  dir: async ({}, use) => {
    const dir = mkdtempSync(join(tmpdir(), "mountli-"));
    await use(dir);
    rmSync(dir, { recursive: true, force: true });
  },
  address: async ({ dir }, use) => {
    const [certificate, key] = [join(dir, "cert.pem"), join(dir, "key.pem")];
    const name = ["-subj", "/CN=127.0.0.1", "-days", "2"];
    const files = ["-keyout", key, "-out", certificate];
    execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", ...files, ...name], { stdio: "ignore" });
    execFileSync(program, ["password", "--dir", dir], { input: `${password}\n`, stdio: ["pipe", "ignore", "inherit"] });
    const port = await freePort();
    const where = ["--listen", `127.0.0.1:${port}`, "--address", `https://127.0.0.1:${port}`];
    const more = ["--certificate", certificate, "--key", key, "--dir", dir, "--no-folders"];
    const { address, stop } = await serve(dir, [...where, ...more]);
    await use(address);
    await stop();
  },
});
test.use({ ignoreHTTPSErrors: true });

const enter = async (page: Page, text: string) => {
  await page.getByLabel("Password").fill(text);
  await page.getByRole("button", { name: "Open" }).click();
};

test("the password opens the door, and signing out closes it", async ({ page, address }) => {
  await page.goto(address);
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);

  await enter(page, "a wrong password");
  await expect(page.getByRole("alert")).toHaveText("This is not the password.");
  await enter(page, password);
  await expect(page.getByRole("heading", { name: "Your servers and cloud storage as ordinary folders" })).toBeVisible();
  await page.reload();
  await expect(page.getByRole("heading", { name: "Your servers and cloud storage as ordinary folders" })).toBeVisible();

  await page.goto(`${address}/#/settings`);
  await page.getByRole("button", { name: /^Sign out/ }).click();
  await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
});

test("guessing gets slow", async ({ page, address }) => {
  await page.goto(address);
  for (const guess of ["first guess 123", "second guess 123", "third guess 123"]) {
    await enter(page, guess);
    await expect(page.getByRole("alert")).toHaveText("This is not the password.");
  }
  await enter(page, password);
  await expect(page.getByRole("alert")).toContainText("Too many wrong passwords.");
});
