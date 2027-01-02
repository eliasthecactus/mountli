import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "./mountli";

const isPhone = (page: Page) => (page.viewportSize()?.width ?? 0) < 700;

test("a computer shows the list and a location, a phone one after the other", async ({ page, address }) => {
  await page.goto(address);
  const list = page.getByRole("region", { name: "Locations" });
  await expect(list.getByRole("listitem")).toHaveCount(4);
  const first = page.getByRole("heading", { name: "Nextcloud" });
  if (isPhone(page)) await expect(first).toBeHidden();
  else await expect(first).toBeVisible();

  await list.getByRole("link", { name: "NAS at home" }).click();
  await expect(page.getByRole("heading", { name: "NAS at home" })).toBeVisible();
  await expect(page.getByText("1 file changed in two places").last()).toBeVisible();
  await expect(page.getByText("Floor plan.dwg", { exact: true })).toBeVisible();
  await expect(page.getByText("431 GB free")).toBeVisible();

  if (isPhone(page)) {
    await expect(list).toBeHidden();
    await page.goBack();
    await expect(list).toBeVisible();
  }
});

test("a location tells what stays on this device", async ({ page, address }) => {
  await page.goto(address);
  await page.getByRole("link", { name: "Nextcloud" }).click();
  await page.getByRole("button", { name: "On this device" }).click();
  await expect(page.getByText("3.2 GB of at most 20 GB")).toBeVisible();
  await expect(page.getByText("Meeting notes")).toBeVisible();
});

test("the appearance changes at once and stays", async ({ page, address }) => {
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto(address);
  const background = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  await page.getByRole("link", { name: "Settings" }).click();
  expect(await background()).toBe("rgb(255, 255, 255)");
  // The choice moves when the engine has stored it, so this is a click and not a `check`.
  await page.getByLabel("Dark").click();
  await expect.poll(background).toBe("rgb(28, 32, 36)");
  await page.reload();
  await expect(page.getByLabel("Dark")).toBeChecked();
  expect(await background()).toBe("rgb(28, 32, 36)");

  // "Like the system" follows while the app is open.
  await page.getByRole("radio", { name: "Like the system" }).click();
  await expect.poll(background).toBe("rgb(255, 255, 255)");
  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(background).toBe("rgb(28, 32, 36)");
});

for (const colorScheme of ["light", "dark"] as const) {
  test(`everybody can use it, ${colorScheme}`, async ({ page, address }) => {
    await page.emulateMedia({ colorScheme });
    await page.goto(address);
    for (const path of ["#/", "#/location/web", "#/location/nas", "#/add", "#/add/sftp", "#/settings"]) {
      await page.evaluate((hash) => {
        location.hash = hash;
      }, path);
      await expect(page.locator(".app")).toBeVisible();
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map(({ id, nodes }) => [path, id, nodes.map((node) => node.target)])).toEqual([]);
    }
    const wider = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
    expect(wider).toBeLessThanOrEqual(0);
  });
}

test("the speed has a limit, and the look stays as it was", async ({ page, address }) => {
  await page.goto(address);
  await page.evaluate(() => {
    location.hash = "#/settings";
  });
  await page.getByLabel("Dark").click();
  await expect(page.getByLabel("Dark")).toBeChecked();
  await page.getByLabel("Upload").selectOption("1 MB/s");
  await expect(page.getByLabel("Upload")).toHaveValue("1000000");
  await page.reload();
  await expect(page.getByLabel("Upload")).toHaveValue("1000000");
  await expect(page.getByLabel("Download")).toHaveValue("0");
  await page.getByLabel("Only at certain times").click();
  await page.getByLabel("From", { exact: true }).fill("22:00");
  await page.getByLabel("Until").fill("06:30");
  await page.getByLabel("Only from Monday to Friday").click();
  await page.reload();
  await expect(page.getByLabel("From", { exact: true })).toHaveValue("22:00");
  await expect(page.getByLabel("Until")).toHaveValue("06:30");
  await expect(page.getByLabel("Only from Monday to Friday")).not.toBeChecked();
  await expect(page.getByLabel("Dark")).toBeChecked();
});

test.describe("a new device", () => {
  test.use({ examples: false });
  test("explains itself and can show examples", async ({ page, address }) => {
    await page.goto(address);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(
      "Your servers and cloud storage as ordinary folders",
    );
    await page.getByRole("button", { name: "Show examples" }).click();
    await expect(page.getByRole("link", { name: "Backups" })).toBeVisible();
    await page.getByRole("button", { name: "Hide examples" }).click();
    await expect(page.getByRole("button", { name: "Show examples" })).toBeVisible();
  });
});
