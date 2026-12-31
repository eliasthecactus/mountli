import { expect, test } from "./mountli";

test("the secret disappears from the address, and the page still works after a reload", async ({ page, address }) => {
  await page.goto(address);
  await expect(page.getByRole("link", { name: "Nextcloud" })).toBeVisible();
  expect(page.url()).not.toContain(new URL(address).hash.slice(1));
  await page.reload();
  await expect(page.getByRole("link", { name: "Nextcloud" })).toBeVisible();
});

test("without the secret there is nothing to see", async ({ page, address }) => {
  await page.goto(new URL("/", address).href);
  await expect(page.getByRole("heading", { name: "This page needs its full address" })).toBeVisible();
  await expect(page.getByText("Nextcloud")).toHaveCount(0);
});

test("a wrong secret does not help", async ({ page, address }) => {
  await page.goto(`${new URL("/", address).href}#${"0".repeat(64)}`);
  await expect(page.getByRole("heading", { name: "This page needs its full address" })).toBeVisible();
});

test("other names for this computer are refused", async ({ request, address }) => {
  const answer = await request.get(new URL("/", address).href, { headers: { Host: "evil.example" } });
  expect(answer.status()).toBe(403);
});

test("nothing is loaded from anywhere else, and the browser reports no problem", async ({ page, address }) => {
  const elsewhere: string[] = [];
  const problems: string[] = [];
  page.on("request", (request) => {
    if (new URL(request.url()).origin !== new URL(address).origin) elsewhere.push(request.url());
  });
  page.on("console", (message) => {
    if (message.type() === "error") problems.push(message.text());
  });
  page.on("pageerror", (error) => problems.push(error.message));
  await page.goto(address);
  await page.getByRole("link", { name: "Backups" }).click();
  await expect(page.getByText("mail-2026-12.zip")).toBeVisible();
  expect({ elsewhere, problems }).toEqual({ elsewhere: [], problems: [] });
});
