// Refuses npm packages without an open licence. The same list for Rust is in deny.toml.

import { readFileSync } from "node:fs";

const open = new Set([
  "0BSD",
  "Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "CC0-1.0",
  "ISC",
  "MIT",
  "MIT-0",
  "MPL-2.0",
  "OFL-1.1",
  "Unlicense",
  "Zlib",
]);
// "A OR B" needs one open licence, everything else needs all of them.
const isOpen = (licence) =>
  licence.split(" OR ").some((choice) => choice.split(" AND ").every((name) => open.has(name.replace(/[()]/g, ""))));

let count = 0;
const refused = [];
for (const file of ["package-lock.json", "docs/package-lock.json"]) {
  for (const [path, { license, link }] of Object.entries(JSON.parse(readFileSync(file, "utf8")).packages)) {
    if (!path || link) continue;
    count += 1;
    if (typeof license !== "string" || !isOpen(license)) refused.push(`${file}: ${path}: ${license ?? "no licence"}`);
  }
}
if (refused.length > 0) {
  console.error(`Without an open licence:\n${refused.join("\n")}`);
  process.exit(1);
}
console.log(`${count} npm packages, all with an open licence.`);
