// Makes every icon from brand/icon.svg. Phones get theirs too, once `tauri ios init` or `tauri android init` has
// created a project. The drawing needs a browser once: npx playwright install chromium

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";

const tauri = createRequire(import.meta.url).resolve("@tauri-apps/cli/tauri.js");
const make = (...args) => execFileSync(process.execPath, [tauri, "icon", ...args], { stdio: "ignore" });
const icons = "src-tauri/icons";
const used = ["32x32.png", "128x128.png", "128x128@2x.png", "icon.icns", "icon.ico", "icon.png", "tray.png"];

if (process.argv.includes("--draw")) await draw();

make("brand/icon.png");
for (const name of readdirSync(icons)) {
  if (!used.includes(name)) rmSync(join(icons, name), { recursive: true });
}

// A Mac does not round the corners by itself.
const mac = mkdtempSync(join(tmpdir(), "mountli-icons-"));
make("brand/icon-mac.png", "-o", mac);
copyFileSync(join(mac, "icon.icns"), join(icons, "icon.icns"));
rmSync(mac, { recursive: true });

/** Draws the pictures in brand/ and for the web pages. Only needed after a change to the SVG. */
async function draw() {
  const { chromium } = await import("@playwright/test");
  const browser = await chromium.launch();
  // `inner` is the size of the picture on a transparent square, `rounded` gives it the corners of a Mac icon.
  const take = async (path, size, inner, rounded, drawing = "brand/icon.svg") => {
    const source = `data:image/svg+xml;base64,${readFileSync(drawing).toString("base64")}`;
    const page = await browser.newPage({ viewport: { width: size, height: size } });
    const corners = rounded ? `clip-path:path('${outline(inner)}')` : "";
    await page.setContent(
      `<body style="margin:0;display:grid;place-items:center;height:100vh"><img src="${source}" width="${inner}" height="${inner}" style="display:block;${corners}">`,
    );
    await page.locator("img").evaluate((image) => image.decode());
    await page.screenshot({ path, omitBackground: true });
    await page.close();
  };
  await take("brand/icon.png", 1024, 1024, false);
  await take("brand/icon-mac.png", 1024, 824, true);
  for (const folder of ["public", "docs/public"]) await take(join(folder, "icon.png"), 256, 256, true);
  await take(join(icons, "tray.png"), 44, 44, false, "brand/tray.svg");
  await browser.close();
}

/** The corner of an Apple icon: a curve that begins gently, not a part of a circle. */
function outline(size) {
  const half = size / 2;
  const points = Array.from({ length: 240 }, (_, index) => {
    const angle = (index / 240) * 2 * Math.PI;
    const at = (value) => half + half * Math.sign(value) * Math.abs(value) ** (2 / 5);
    return `${at(Math.cos(angle)).toFixed(1)} ${at(Math.sin(angle)).toFixed(1)}`;
  });
  return `M${points.join("L")}Z`;
}
