// Takes the pictures for the documentation, from the real interface with made-up locations.
// First: npm run build && cargo build -p mountli && npx playwright install chromium

import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { chromium } from "@playwright/test";

const folder = "docs/public/screens";
const program = join(process.env.CARGO_TARGET_DIR ?? "target", "debug", "mountli");
mkdirSync(folder, { recursive: true });

const server = spawn(program, ["serve", "--examples", "--port", "0"], { stdio: ["ignore", "pipe", "inherit"] });
let address;
for await (const line of createInterface({ input: server.stdout })) {
  address = line.match(/http:\S+/)?.[0];
  if (address) break;
}

const browser = await chromium.launch();
const take = async (name, size, colorScheme, open) => {
  const page = await browser.newPage({ viewport: size, colorScheme, deviceScaleFactor: 2, reducedMotion: "reduce" });
  await page.goto(address);
  await page.getByRole("region", { name: "Locations" }).waitFor();
  if (open) {
    await page.getByRole("link", { name: open }).click();
    await page.getByRole("heading", { name: open, level: 1 }).waitFor();
  }
  await page.mouse.move(size.width - 1, size.height - 1);
  await page.screenshot({ path: `${folder}/${name}.webp`, type: "webp", quality: 88 });
  await page.close();
};
const computer = { width: 1100, height: 640 };
await take("computer-light", computer, "light");
await take("computer-dark", computer, "dark");
await browser.close();
server.kill();
