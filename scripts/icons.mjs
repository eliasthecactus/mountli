// Makes every icon from the two pictures in brand/. Phones get theirs too, once `tauri ios init` or
// `tauri android init` has created a project.

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";

const tauri = createRequire(import.meta.url).resolve("@tauri-apps/cli/tauri.js");
const make = (...args) => execFileSync(process.execPath, [tauri, "icon", ...args], { stdio: "ignore" });
const icons = "src-tauri/icons";
const used = ["32x32.png", "128x128.png", "128x128@2x.png", "icon.icns", "icon.ico", "icon.png"];

make("brand/icon.png");
for (const name of readdirSync(icons)) {
  if (!used.includes(name)) rmSync(join(icons, name), { recursive: true });
}

// A Mac does not round the corners by itself.
const mac = mkdtempSync(join(tmpdir(), "mountli-icons-"));
make("brand/icon-mac.png", "-o", mac);
copyFileSync(join(mac, "icon.icns"), join(icons, "icon.icns"));
rmSync(mac, { recursive: true });
