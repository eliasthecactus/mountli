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

test("an encrypted folder is created, and opened only with its password", async ({ page, address }) => {
  const fill = async (password: string) => {
    await page.goto(address);
    await page.getByRole("link", { name: "Add a location" }).last().click();
    // The list next to it says "WebDAV" as well, once there is a location.
    await expect(page.getByRole("heading", { name: "Add a location" })).toBeVisible();
    await page.getByRole("main").getByRole("link", { name: "WebDAV" }).click();
    await page.getByLabel("Address").fill(cloud);
    await page.getByLabel(/^Only this folder/).fill("/Secret");
    await page.getByLabel(/^Password of the encrypted folder/).fill(password);
    await page.getByRole("button", { name: "Connect" }).click();
  };
  await fill("a public password");
  const notice = page.getByRole("alert");
  await expect(notice).toContainText("Create an encrypted folder?");
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
  const create = notice.getByRole("button", { name: "Create it" });
  await expect(create).toBeDisabled();
  await notice.getByLabel("The same password once more").fill("a public passwort");
  await expect(create).toBeDisabled();
  await notice.getByLabel("The same password once more").fill("a public password");
  await create.click();
  await expect(page.getByText("Everything is on the server")).toBeVisible();

  await fill("another password");
  await expect(page.getByRole("alert")).toHaveText("The password of the encrypted folder is wrong.");
});
