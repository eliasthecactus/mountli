// Working with files in a browser, on a real server.

import { type ChildProcess, spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "./mountli";

const program = join(process.env.CARGO_TARGET_DIR ?? "target", "debug", "mountli-testserver");
let server: ChildProcess;
let cloud: string;

// Each test changes files, so each has a server of its own.
test.beforeEach(async () => {
  server = spawn(program, ["127.0.0.1:0"], { stdio: ["ignore", "pipe", "inherit"] });
  cloud = await new Promise((resolve, reject) => {
    server.once("error", reject);
    createInterface({ input: server.stdout! }).once("line", resolve);
  });
});
test.afterEach(() => void server.kill());
test.use({ examples: false });

const text = (name: string, content: string) => ({ name, mimeType: "text/plain", buffer: Buffer.from(content) });
const files = (page: Page) => page.getByRole("region", { name: "Files", exact: true });
const choose = (page: Page) => page.getByLabel("Upload");
const content = (path: string) =>
  fetch(new URL(path, cloud)).then((answer) => (answer.ok ? answer.text() : `${answer.status}`));

async function open(page: Page, address: string) {
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "WebDAV" }).click();
  await page.getByLabel("Address").fill(cloud);
  await page.getByLabel("Name", { exact: false }).last().fill("Cloud");
  await page.getByRole("button", { name: "Connect" }).click();
  await page.getByRole("button", { name: "Files" }).click();
  await expect(files(page).getByRole("button", { name: "New folder" })).toBeVisible();
}

async function accessible(page: Page) {
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
}

test("a file goes up, is shown, and comes back the same", async ({ page, address }) => {
  const problems: string[] = [];
  page.on("console", (message) => message.type() === "error" && problems.push(message.text()));
  await open(page, address);
  const page_ = "<script>document.title = 'taken over'</script><h1>Hello</h1>";
  await choose(page).setInputFiles([text("Page.html", page_), text("Plan.bin", "0123456789")]);
  await files(page).getByRole("button", { name: "Page.html", exact: true }).click();
  const preview = page.getByRole("dialog", { name: "Page.html" });
  await expect(preview.getByText(page_)).toBeVisible();
  expect(await page.title()).toBe("Mountli");
  await accessible(page);
  await preview.getByRole("button", { name: "Close" }).click();
  await expect(preview).toBeHidden();

  const coming = page.waitForEvent("download");
  await files(page).getByRole("link", { name: "Plan.bin", exact: true }).click();
  const download = await coming;
  expect(download.suggestedFilename()).toBe("Plan.bin");
  expect(readFileSync(await download.path(), "utf8")).toBe("0123456789");
  await expect.poll(() => content("Plan.bin")).toBe("0123456789");
  expect(problems).toEqual([]);
});

test("a file is found by its name, also in another folder", async ({ page, address }) => {
  await open(page, address);
  await files(page).getByRole("button", { name: "New folder" }).click();
  await files(page).getByLabel("Name of the folder").fill("Letters");
  await files(page).getByRole("button", { name: "Create" }).click();
  await files(page).getByRole("button", { name: "Letters", exact: true }).click();
  await expect(files(page).getByRole("navigation").getByText("Letters")).toBeVisible();
  await choose(page).setInputFiles([text("Übersicht.bin", "one"), text("Other.bin", "two")]);
  await expect(files(page).getByRole("link", { name: "Übersicht.bin", exact: true })).toBeVisible();
  await files(page).getByRole("button", { name: "Top" }).click();

  const search = files(page).getByRole("searchbox", { name: "Search" });
  await search.fill("über");
  const hit = files(page).getByRole("button", { name: "Übersicht.bin", exact: true });
  await expect(hit).toBeVisible();
  await expect(files(page).getByRole("search").getByText("Letters", { exact: true })).toBeVisible();
  // Only what was found, and not the folder below it.
  await expect(files(page).getByRole("listitem")).toHaveCount(1);
  await accessible(page);
  await hit.click();
  await expect(search).toHaveValue("");
  await expect(files(page).getByRole("link", { name: "Download", exact: true })).toBeVisible();
  await expect(files(page).getByRole("link", { name: "Other.bin", exact: true })).toBeVisible();

  await search.fill("nowhere");
  await expect(files(page).getByText("Nothing with this name.")).toBeVisible();
  await search.press("Escape");
  await expect(search).toHaveValue("");
});

test("a page from the storage runs no script, even when somebody opens its address", async ({ page, address }) => {
  await open(page, address);
  await choose(page).setInputFiles(text("Picture.svg", `<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>`));
  await files(page).getByRole("button", { name: "More: Picture.svg" }).click();
  const link = await files(page).getByRole("link", { name: "Download", exact: true }).getAttribute("href");
  let alerts = 0;
  page.on("dialog", (dialog) => {
    alerts++;
    void dialog.dismiss();
  });
  await page.goto(new URL(`${link}?show=true`, address).href);
  await expect(page.getByText("onload=")).toBeVisible();
  expect(alerts).toBe(0);
});

test("a name that is taken is never replaced without asking", async ({ page, address }) => {
  await open(page, address);
  const uploads = page.getByRole("region", { name: "Uploads" });
  await choose(page).setInputFiles(text("Letter.txt", "one"));
  await expect.poll(() => content("Letter.txt")).toBe("one");
  await choose(page).setInputFiles(text("Letter.txt", "two"));
  await expect(uploads.getByText("There is a file with this name already.")).toBeVisible();
  await accessible(page);
  await uploads.getByRole("button", { name: "Keep both" }).click();
  await expect(files(page).getByRole("button", { name: "Letter (2).txt", exact: true })).toBeVisible();
  await choose(page).setInputFiles(text("Letter.txt", "three"));
  await uploads.getByRole("button", { name: "Replace it" }).click();
  await expect(uploads).toBeHidden();
  await expect.poll(() => content("Letter.txt")).toBe("three");
  await expect.poll(() => content("Letter%20(2).txt")).toBe("two");
});

test("files get new names, move into new folders, and go", async ({ page, address }) => {
  await open(page, address);
  await choose(page).setInputFiles(text("Draft.txt", "words"));
  await files(page).getByRole("button", { name: "New folder" }).click();
  await page.getByLabel("Name of the folder").fill("Letters");
  await page.getByRole("button", { name: "Create" }).click();
  await expect(files(page).getByRole("button", { name: "Letters", exact: true })).toBeVisible();

  await files(page).getByRole("button", { name: "More: Draft.txt" }).click();
  await accessible(page);
  await files(page).getByRole("button", { name: "Rename" }).click();
  // The ending stays when somebody starts to type.
  await page.keyboard.type("Final");
  await page.keyboard.press("Enter");
  await files(page).getByRole("button", { name: "More: Final.txt" }).click();
  await files(page).getByRole("button", { name: "Move", exact: true }).click();
  await files(page).getByRole("button", { name: "Letters", exact: true }).click();
  await expect(page.getByText("This folder is empty.")).toBeVisible();
  await page.getByRole("button", { name: "Move it here" }).click();
  await expect(files(page).getByRole("button", { name: "Final.txt", exact: true })).toBeVisible();
  await expect.poll(() => content("Letters/Final.txt")).toBe("words");
  expect(await content("Draft.txt")).toBe("404");

  await files(page).getByRole("button", { name: "More: Final.txt" }).click();
  await files(page).getByRole("button", { name: "Delete" }).click();
  await files(page).getByRole("button", { name: "Keep it" }).click();
  await files(page).getByRole("button", { name: "Delete" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Delete" }).click();
  await expect(page.getByText("This folder is empty.")).toBeVisible();
  await expect.poll(() => content("Letters/Final.txt")).toBe("404");
});

test("the settings show who is signed in, and signing out closes the door", async ({ page, address, browser }) => {
  await page.goto(address);
  const other = await browser.newPage();
  await other.goto(address);
  await expect(other.getByRole("heading", { level: 1 })).toBeVisible();
  await page.goto(new URL("/#/settings", address).href);
  const devices = page.getByRole("region", { name: "Signed in" });
  await expect(devices.getByRole("listitem")).toHaveCount(2);
  await accessible(page);
  await devices.getByRole("listitem").nth(1).getByRole("button").click();
  await expect(devices.getByRole("listitem")).toHaveCount(1);
  await other.reload();
  await expect(other.getByRole("heading", { name: "This page needs its full address" })).toBeVisible();
  await devices.getByRole("button", { name: /^Sign out/ }).click();
  await expect(page.getByRole("heading", { name: "This page needs its full address" })).toBeVisible();
  await other.close();
});
