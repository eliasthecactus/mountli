// A real location in a real browser, from the form to the last button.

import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import { expect, program as mountli, test } from "./mountli";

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
  await page.getByLabel(/^Name/).fill("Cloud");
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
  await page.getByLabel(/^Name/).fill("Archive");
  await page.getByLabel(/^Read only/).check();
  await page.getByLabel(/^Never upload/).fill("a/b");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByRole("alert")).toContainText("no slash");
  await page.getByLabel(/^Never upload/).fill("node_modules\n*.iso");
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

test("the interface speaks the language that somebody has chosen", async ({ page, address }) => {
  await page.goto(address);
  await page.getByRole("link", { name: "Settings" }).click();
  await page.getByLabel("Language").selectOption({ label: "Deutsch" });
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Einstellungen");
  await expect(page.locator("html")).toHaveAttribute("lang", "de");

  // What the engine and the forms say is translated as well.
  await page.goto(`${new URL(address).origin}/#/add/webdav`);
  await page.getByLabel("Adresse").fill("http://127.0.0.1:9");
  await page.getByRole("button", { name: "Verbinden" }).click();
  await expect(page.getByRole("alert")).toContainText("Der Server ist nicht erreichbar");

  await page.goto(`${new URL(address).origin}/#/settings`);
  await page.getByLabel("Sprache").selectOption({ label: "Wie das System" });
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Settings");
});

test.describe("somebody with a French browser", () => {
  test.use({ locale: "fr-CH" });
  test("gets French without asking", async ({ page, address }) => {
    await page.goto(address);
    await expect(page.getByRole("link", { name: "Ajouter un emplacement" }).last()).toBeVisible();
  });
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
  await expect(page.getByText("old: Mountli does not find the storage")).toBeVisible();
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
  await page.getByRole("button", { name: /^Mountain Duck/ }).click();
  await page.getByRole("link", { name: "From the duck WebDAV" }).click();
  await expect(page.getByLabel("Address")).toHaveValue(cloud.replace(/\/$/, ""));
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("heading", { name: "From the duck" })).toBeVisible();
  await page.goto(`${address.split("#")[0]}#/add`);
  const others = page.getByRole("region", { name: "From another program" });
  await expect(others.getByText("old: Mountli")).toBeVisible();
  await expect(others.getByRole("link")).toHaveCount(0);
});

test("locations move to another computer in a file", async ({ page, address }) => {
  const dir = mkdtempSync(join(tmpdir(), "mountli-other-"));
  const [file, password] = [join(dir, "moving.json"), "correct horse"];
  const env = {
    ...process.env,
    MOUNTLI_DIR: join(dir, "data"),
    MOUNTLI_KEY_FILE: join(dir, "vault.key"),
    MOUNTLI_PASSWORD: "secret",
    MOUNTLI_FILE_PASSWORD: password,
  };
  execFileSync(mountli, ["add", "Office", "webdav", `address=${cloud}`, "--never", "*.iso"], { env });
  execFileSync(mountli, ["export", "--logins", file], { env });

  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.locator('input[type="file"]').setInputFiles(file);
  await page.getByLabel("Password for the file").fill("something else");
  await page.getByRole("button", { name: "Add the locations" }).click();
  await expect(page.getByRole("alert")).toContainText("not the password");
  await page.getByLabel("Password for the file").fill(password);
  await page.getByRole("button", { name: "Add the locations" }).click();
  await expect(page.getByText("1 location is new.")).toBeVisible();
  await page.locator('input[type="file"]').setInputFiles([]);
  await page.evaluate(() => {
    location.hash = "#/";
  });
  await page.getByRole("link", { name: /Office/ }).click();
  await page.getByRole("link", { name: "Change" }).click();
  await expect(page.getByLabel(/^Never upload/)).toHaveValue("*.iso");

  // From a browser, the file goes out as well, but without any login.
  await page.evaluate(() => {
    location.hash = "#/settings";
  });
  const arrives = page.waitForEvent("download");
  await page.getByRole("button", { name: "Save the file" }).click();
  const written = JSON.parse(readFileSync(await (await arrives).path(), "utf8"));
  expect(written.locations).toHaveLength(1);
  expect(written.logins).toBeUndefined();
  const refused = await page.evaluate(async () => {
    const body = JSON.stringify({ password: "correct horse" });
    const headers = { "Content-Type": "application/json" };
    return (await fetch("/api/call/locations.export", { method: "POST", headers, body })).status;
  });
  expect(refused).toBe(403);
  rmSync(dir, { recursive: true, force: true });
});

test("an earlier version of a file comes back", async ({ page, address }) => {
  const send = (method: string, path: string, body?: string, headers = {}) =>
    fetch(`${new URL(cloud).origin}/remote.php${path}`, { method, body, headers });
  for (const folder of ["", "/dav", "/dav/files", "/dav/files/bea"]) await send("MKCOL", folder);
  const file = "/dav/files/bea/Plan.txt";
  await send("PUT", file, "the first one", { "x-oc-mtime": "1780000000" });
  await send("PUT", file, "the second", { "x-oc-mtime": "1790000000" });

  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "WebDAV" }).click();
  await page.getByLabel("Address").fill(`${new URL(cloud).origin}/remote.php/dav/files/bea`);
  await page.getByLabel(/^Name/).fill("Cloud");
  await page.getByRole("button", { name: "Connect" }).click();
  await page.getByRole("button", { name: "Files" }).click();

  const more = page.getByRole("button", { name: "More: Plan.txt" });
  await more.click();
  await page.getByRole("button", { name: "Earlier versions" }).click();
  const versions = page.getByRole("list", { name: "Earlier versions: Plan.txt" }).getByRole("listitem");
  await expect(versions).toHaveCount(1);
  await expect(versions).toContainText("13 bytes");
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);

  await versions.getByRole("button", { name: /^Restore/ }).click();
  await expect(page.getByRole("status")).toContainText("Done.");
  await expect(versions).toHaveCount(2);
  await expect(page.getByText(/^13 bytes, /)).toBeVisible();
  expect(await (await send("GET", file)).text()).toBe("the first one");
  await more.click();
  await expect(versions).toHaveCount(0);
});

test("what was deleted comes back from the trash", async ({ page, address }) => {
  const send = (method: string, path: string, body?: string) =>
    fetch(`${new URL(cloud).origin}/remote.php${path}`, { method, body });
  const top = `/dav/files/carl-${test.info().project.name}`;
  for (const folder of ["", "/dav", "/dav/files", top, `${top}/Trip`]) await send("MKCOL", folder);
  await send("PUT", `${top}/Trip/Map.txt`, "the map");
  await send("PUT", `${top}/Plan.txt`, "the first one");
  await send("DELETE", `${top}/Trip/Map.txt`);
  await send("DELETE", `${top}/Trip`);
  await send("DELETE", `${top}/Plan.txt`);
  await send("PUT", `${top}/Plan.txt`, "another");

  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "WebDAV" }).click();
  await page.getByLabel("Address").fill(`${new URL(cloud).origin}/remote.php${top}`);
  await page.getByLabel("Name", { exact: false }).last().fill("Cloud");
  await page.getByRole("button", { name: "Connect" }).click();
  await page.getByRole("button", { name: "Files" }).click();
  // Without a mouse.
  const button = page.getByRole("button", { name: "Trash", exact: true });
  await button.press("Enter");
  const region = page.getByRole("region", { name: "Trash" });
  const rows = region.getByRole("list", { name: "Trash" }).getByRole("listitem");
  await expect(rows).toHaveCount(3);
  await expect(rows.first()).toContainText("Plan.txt");
  await expect(rows.first()).toContainText("13 bytes");
  await expect(rows.last()).toContainText("from Trip");
  await expect(page.getByRole("button", { name: "Back to the files" })).toBeFocused();
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);

  // The folder around it has to come first.
  await rows.getByRole("button", { name: "Restore: Map.txt" }).click();
  await expect(region.getByRole("alert")).toContainText("Restore that folder first");
  await rows.getByRole("button", { name: "Restore: Trip" }).click();
  await expect(region.getByRole("status")).toContainText('"Trip" is back.');
  await rows.getByRole("button", { name: "Restore: Map.txt" }).click();
  await expect(region.getByRole("status")).toContainText('"Map.txt" is back in Trip.');
  await rows.getByRole("button", { name: "Restore: Plan.txt" }).click();
  await expect(region.getByRole("status")).toContainText('this one came back as "Plan (restored).txt"');
  await expect(region.getByText("The trash is empty.")).toBeVisible();
  expect(await (await send("GET", `${top}/Plan.txt`)).text()).toBe("another");
  expect(await (await send("GET", `${top}/Trip/Map.txt`)).text()).toBe("the map");

  await page.getByRole("button", { name: "Back to the files" }).press("Enter");
  await expect(button).toBeFocused();
  const files = page.getByRole("region", { name: "Files" }).getByRole("listitem");
  await expect(files.filter({ hasText: "Plan (restored).txt" })).toBeVisible();
  await expect(files.filter({ hasText: "Trip" })).toBeVisible();

  // Whoever may only look sees what is in there, and no way to change it.
  await send("DELETE", `${top}/Plan.txt`);
  await page.getByRole("link", { name: "Change" }).click();
  await page.getByLabel(/^Read only/).check();
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("button", { name: "Files" }).click();
  await button.click();
  await expect(rows).toHaveCount(1);
  await expect(page.getByText("nothing can be restored here")).toBeVisible();
  await expect(region.getByRole("button", { name: /^Restore/ })).toHaveCount(0);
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
  // The key is made of the password on purpose slowly, and here without optimisation.
  await expect(page.getByText("Everything is on the server")).toBeVisible({ timeout: 20_000 });

  await fill("another password");
  await expect(page.getByRole("alert")).toHaveText("The password of the encrypted folder is wrong.");
});

test("a folder of rclone is taken over, and its passwords are only believed if they open something", async ({
  page,
  address,
}) => {
  // Both passwords are "potato", from the tests of rclone.
  const text = `[dav]
type = webdav
url = ${cloud}
[secret]
type = crypt
remote = dav:Sealed
password = YWFhYWFhYWFhYWFhYWFhYXMaGgIlEQ
password2 = YmJiYmJiYmJiYmJiYmJiYp3gcEWbAw
`;
  const open = async () => {
    await page.goto(address);
    await page.getByRole("link", { name: "Add a location" }).last().click();
    const file = { name: "rclone.conf", mimeType: "text/plain", buffer: Buffer.from(text) };
    await page.getByLabel("Choose files").setInputFiles([file]);
    await page.getByRole("link", { name: "secret WebDAV", exact: true }).click();
    await expect(page.getByLabel(/^Encrypted with/)).toHaveValue("rclone");
    await expect(page.getByLabel(/^Only this folder/)).toHaveValue("/Sealed");
  };
  await open();
  await page.getByLabel(/^Names of the files/).selectOption("Not encrypted");
  await expect(page.getByLabel(/^Names of the folders/)).toHaveCount(0);
  await expect(page.getByLabel(/^Ending of the encrypted files/)).toBeVisible();
  await page.getByLabel(/^Names of the files/).selectOption("Encrypted (usual)");
  await page.getByRole("button", { name: "Connect" }).click();
  const notice = page.getByRole("alert");
  await expect(notice).toContainText("Use these passwords from now on?");
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
  const use = notice.getByRole("button", { name: "Use them" });
  await notice.getByLabel("The same password once more").fill("potato");
  await expect(use).toBeDisabled();
  await notice.getByLabel("The second password once more").fill("potato");
  await use.click();
  await expect(page.getByText("Everything is on the server")).toBeVisible();

  // Now there is something that only these passwords open.
  await page.getByRole("button", { name: "Files" }).click();
  await page.getByRole("button", { name: "New folder" }).click();
  await page.getByLabel("Name of the folder").fill("Taxes");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: /^Taxes/ }).first()).toBeVisible();
  await expect(async () => {
    const answer = await fetch(`${cloud.replace(/\/$/, "")}/Sealed`, { method: "PROPFIND", headers: { depth: "1" } });
    const listing = await answer.text();
    expect(listing).toMatch(/Sealed\/[0-9a-v]{26}/);
    expect(listing).not.toContain("Taxes");
  }).toPass();
  await open();
  await page.getByLabel(/^Second password/).fill("tomato");
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("alert")).toContainText("Nothing in this folder opens with what you typed.");
  await page.getByLabel(/^Second password/).fill("potato");
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByText("Everything is on the server")).toBeVisible();

  // Changing the name needs no password again.
  await page.getByRole("link", { name: "Change" }).click();
  await expect(page.getByLabel(/^Second password/)).toHaveAttribute("placeholder", "Unchanged");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("Everything is on the server")).toBeVisible();
});

test("the photos of a phone go into a folder if somebody wants that, and the phone allows it", async ({
  page,
  address,
}) => {
  const sent: { form: { photos: string } }[] = [];
  await page.route("**/api/call/overview", async (route) => {
    const answer = await route.fetch();
    const overview = await answer.json();
    await route.fulfill({ response: answer, json: { ...overview, can: { ...overview.can, photos: true } } });
  });
  await page.route("**/api/call/location.test", async (route) => {
    sent.push(route.request().postDataJSON());
    await route.fulfill({ status: 400, json: { code: "login", message: "The server does not accept the login." } });
  });
  // What the app on Android offers to its window.
  await page.addInitScript(() => {
    let asked = 0;
    window.android = {
      paint: () => {},
      photos: () => asked > 1,
      askForPhotos: () => {
        asked += 1;
        window.dispatchEvent(new Event("photos"));
      },
    };
  });
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "WebDAV" }).click();
  await page.getByLabel("Address").fill("https://a.example");
  const wanted = page.getByLabel("Bring the photos and videos of this phone here");
  const connect = page.getByRole("button", { name: "Connect" });
  await connect.click();
  await expect.poll(() => sent.at(-1)?.form.photos).toBe("");

  // The first answer is no. Then the window says so, and asks again.
  await wanted.check();
  await expect(page.getByText("Mountli may not see the photos")).toBeVisible();
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
  await page.getByRole("button", { name: "Allow it" }).click();
  await expect(page.getByText("Mountli may not see the photos")).toBeHidden();
  await expect(page.getByLabel("Folder for the photos")).toHaveValue("/Photos");
  await page.getByLabel("Folder for the photos").fill("/Family/Anna");
  await connect.click();
  await expect.poll(() => sent.at(-1)?.form.photos).toBe("/Family/Anna");

  // The iPhone asks by itself, and answers the engine instead of the window.
  let granted = false;
  const questions: boolean[] = [];
  await page.route("**/api/call/photos.allowed", async (route) => {
    questions.push(route.request().postDataJSON().ask);
    await route.fulfill({ json: granted });
  });
  await page.evaluate(() => delete window.android);
  await wanted.uncheck();
  await wanted.check();
  await expect(page.getByText("Mountli may not see the photos")).toBeVisible();
  granted = true;
  await page.getByRole("button", { name: "Allow it" }).click();
  await expect(page.getByText("Mountli may not see the photos")).toBeHidden();
  expect(questions).toContain(true);

  // Nothing can go into a location that is read only.
  await page.getByLabel("Read only").check();
  await expect(wanted).toBeHidden();
});
