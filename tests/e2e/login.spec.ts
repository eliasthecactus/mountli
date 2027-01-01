// Signing in with the browser. The Nextcloud is an imitation that really answers. For the other three, a browser that
// shows Mountli cannot be led back to it, so there the answers of the engine are made up.

import { type ChildProcess, spawn } from "node:child_process";
import { join } from "node:path";
import { createInterface } from "node:readline";
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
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

const everybody = async (page: Page) => {
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map(({ id, nodes }) => [id, nodes.map((node) => node.target)])).toEqual([]);
};

test("a Nextcloud is added without typing a password", async ({ page, address }) => {
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "Nextcloud" }).click();
  await expect(page.getByLabel("App password")).toBeHidden();
  await page.getByLabel("Address").fill(cloud);
  const opened = page.waitForEvent("popup");
  await page.getByRole("button", { name: "Sign in with the browser" }).click();
  const login = await opened;
  await expect(page.getByText("Waiting for your browser")).toBeVisible();
  await everybody(page);

  await login.getByRole("button", { name: "Grant access" }).click();
  await expect(page.getByRole("heading", { name: "Nextcloud" })).toBeVisible();
  await page.getByRole("button", { name: "Files" }).click();
  await expect(page.getByText("Welcome.txt")).toBeVisible();

  // Later, it can sign in again and stays the same location.
  await page.getByRole("link", { name: "Change" }).click();
  await expect(page.getByLabel("User name")).toHaveValue("anna@example.ch");
  const again = page.waitForEvent("popup");
  await page.getByRole("button", { name: "Sign in again" }).click();
  await (await again).getByRole("button", { name: "Grant access" }).click();
  await expect(page.getByText("Everything is on the server")).toBeVisible();
});

test("a login can be left, and the app password still works", async ({ page, address }) => {
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "Nextcloud" }).click();
  await page.getByLabel("Address").fill("http://127.0.0.1:9");
  await page.getByRole("button", { name: "Sign in with the browser" }).click();
  await expect(page.getByRole("alert")).toBeVisible();

  await page.getByLabel("Address").fill(cloud);
  await page.getByRole("button", { name: "Sign in with the browser" }).click();
  const canceled = page.waitForRequest("**/api/call/login.cancel");
  await page.getByRole("button", { name: "Cancel" }).click();
  await canceled;
  await page.getByRole("button", { name: "Use an app password instead" }).click();
  await page.getByLabel("User name").fill("anna@example.ch");
  await page.getByLabel("App password").fill("wrong");
  await page.getByRole("button", { name: "Connect" }).click();
  await expect(page.getByRole("alert")).toContainText("login");
});

test("only what works here is offered", async ({ page, address }) => {
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await expect(page.getByRole("link", { name: "Nextcloud" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Dropbox" })).toBeHidden();
  await expect(page.getByText("can only be added in the Mountli app on a computer")).toBeVisible();
});

test("a service asks for an own client ID, and only as long as Mountli has none", async ({ page, address }) => {
  let known: string[] = [];
  const sent: Record<string, { form: Record<string, unknown> }> = {};
  await page.route("**/api/call/overview", async (route) => {
    const answer = await route.fetch();
    await route.fulfill({ response: answer, json: { ...(await answer.json()), signIn: { here: true, known } } });
  });
  await page.route("**/api/call/login.begin", async (route) => {
    sent.begin = route.request().postDataJSON();
    await route.fulfill({ json: { login: "1", address: `${cloud}/page` } });
  });
  await page.route("**/api/call/login.cancel", (route) => route.fulfill({ json: null }));
  let state: object = { state: "waiting" };
  await page.route("**/api/call/login.state", (route) => route.fulfill({ json: state }));
  await page.route("**/api/call/location.test", async (route) => {
    sent.test = route.request().postDataJSON();
    await route.fulfill({ status: 400, json: { code: "login", message: "The server does not accept the login." } });
  });
  await page.goto(address);
  await page.getByRole("link", { name: "Add a location" }).last().click();
  await page.getByRole("link", { name: "Google Drive" }).click();
  await expect(page.getByRole("link", { name: "Show me how" })).toHaveAttribute("href", /cloud-accounts#googledrive$/);
  await everybody(page);
  await page.getByLabel("Client ID", { exact: true }).fill("me");
  await page.getByLabel("Client secret").fill("not so secret");

  // A no is said, and nothing that was typed is lost.
  const begin = page.getByRole("button", { name: "Sign in with the browser" });
  await begin.click();
  await expect(page.getByText("Waiting for your browser")).toBeVisible();
  expect(sent.begin?.form).toMatchObject({ options: { client: "me" }, secrets: { client: "not so secret" } });
  state = { state: "failed", problem: { code: "login-declined", message: "You did not allow it." } };
  await expect(page.getByRole("alert")).toHaveText("You did not allow it.");
  await expect(page.getByLabel("Client ID", { exact: true })).toHaveValue("me");

  // After a yes, the form goes on by itself, with the number of the login.
  state = { state: "done", user: null };
  await begin.click();
  await expect(page.getByText("Signed in.")).toBeVisible();
  await expect(page.getByRole("alert")).toHaveText("The server does not accept the login.");
  expect(sent.test?.form.login).toBe("1");
  await expect(page.getByRole("button", { name: "Connect" })).toBeVisible();

  known = ["onedrive"];
  await page.reload();
  await page.evaluate(() => {
    location.hash = "#/add/onedrive";
  });
  await expect(page.getByRole("heading", { name: "OneDrive" })).toBeVisible();
  await expect(page.getByLabel("Application (client) ID")).toBeHidden();
  await expect(begin).toBeVisible();
});
