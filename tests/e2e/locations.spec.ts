// A real location in a real browser, from the form to the last button.

import { type ChildProcess, spawn } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "./mountli";

const program = join(process.env.CARGO_TARGET_DIR ?? "target", "debug", "mountli-testserver");
let server: ChildProcess;
let cloud: string;

test.beforeAll(async () => {
  server = spawn(program, ["127.0.0.1:0"], { stdio: ["ignore", "pipe", "inherit"] });
  cloud = await new Promise((resolve, reject) => {
    server.once("error", reject);
    createInterface({ input: server.stdout! }).once("line", resolve);
  });
});
test.afterAll(() => void server.kill());
test.use({ examples: false });

test("a location is added, looked at, changed and removed", async ({ page, address }) => {
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "WebDAV" }).click();

  // What does not work is said at once, and nothing that was typed is lost.
  await page.getByLabel("Address").fill("http://127.0.0.1:9");
  await page.getByLabel("Name", { exact: false }).last().fill("Cloud");
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);

  await page.getByLabel("Address").fill(cloud);
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("heading", { name: "Cloud" })).toBeVisible();
  await expect(page.getByText("Everything is on the server")).toBeVisible();

  await page.getByRole("button", { name: "Files" }).click();
  const rows = page.getByRole("region", { name: "Files" }).getByRole("listitem");
  await expect(rows.first()).toBeVisible();
  await rows.getByRole("button", { name: "Notes", exact: true }).click();
  await expect(page.getByRole("navigation", { name: "Files" })).toContainText("Notes");
  const pin = rows.first().getByRole("button", { name: /^Always keep/ });
  await pin.click();
  await expect(rows.first().getByText("Kept on this device")).toBeVisible();
  await page.getByRole("button", { name: "On this device" }).click();
  await expect(page.getByText("Always kept on this device")).toBeVisible();

  await page.getByRole("link", { name: "Change" }).click();
  await expect(page.getByLabel("Address")).toHaveValue(cloud);
  await page.getByLabel("Name", { exact: false }).last().fill("Archive");
  await page.getByLabel(/^Read only/).check();
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("heading", { name: "Archive" })).toBeVisible();
  await expect(page.getByText("read only")).toBeVisible();

  await page.getByRole("button", { name: "Disconnect" }).click();
  await expect(page.getByText("Not connected").last()).toBeVisible();
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByText("Everything is saved")).toBeVisible();

  await page.getByRole("button", { name: "Remove" }).click();
  await page.getByRole("button", { name: "Keep it" }).click();
  await page.getByRole("button", { name: "Remove" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(
    "Your servers and cloud storage as ordinary folders",
  );
});

test("a bookmark of another program becomes a location", async ({ page, address }) => {
  const { hostname, port, pathname } = new URL(cloud);
  const values = { Protocol: "dav", Nickname: "From the duck", Hostname: hostname, Port: port, Path: pathname };
  const entries = Object.entries(values).map(([key, value]) => `<key>${key}</key><string>${value}</string>`);
  const text = `<plist version="1.0"><dict>${entries.join("")}</dict></plist>`;
  const file = (name: string, content: string) => ({ name, mimeType: "text/plain", buffer: Buffer.from(content) });
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page
    .getByLabel("Choose files")
    .setInputFiles([file("a.duck", text), file("rclone.conf", "[old]\ntype = crypt\nremote = a:b")]);
  await expect(page.getByText("old: Folders that are encrypted with rclone crypt")).toBeVisible();
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
  await page.getByRole("button", { name: /^Mountain Duck/ }).click();
  await page.getByRole("link", { name: "From the duck WebDAV" }).click();
  await expect(page.getByLabel("Address")).toHaveValue(cloud.replace(/\/$/, ""));
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("heading", { name: "From the duck" })).toBeVisible();
  await page.goto(`${address.split("#")[0]}#/add`);
  const others = page.getByRole("region", { name: "From another program" });
  await expect(others.getByText("old: Folders")).toBeVisible();
  await expect(others.getByRole("link")).toHaveCount(0);
});
