// Dependency license gate for Lyrion frontend (M0).
// Reads package-lock.json and node_modules package metadata; uses the same
// allowlist as Folia-Research/architecture/DEPENDENCY_LICENSE_AUDIT.md.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const ALLOWED = new Set([
  "MIT",
  "Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "ISC",
  "Zlib",
  "Unlicense",
  "MPL-2.0",
]);
const DENY_TOKENS = ["GPL", "AGPL", "LGPL", "SSPL", "BUSL", "Proprietary"];

function evaluateExpression(expr) {
  const tokens = expr.match(/\(|\)|[A-Za-z0-9.+-]+/g) ?? [];
  let pos = 0;
  function parseOr() {
    let value = parseAnd();
    while (tokens[pos] === "OR") {
      pos += 1;
      const rhs = parseAnd();
      value = value || rhs;
    }
    return value;
  }
  function parseAnd() {
    let value = parsePrimary();
    while (tokens[pos] === "AND") {
      pos += 1;
      const rhs = parsePrimary();
      value = value && rhs;
    }
    return value;
  }
  function parsePrimary() {
    const token = tokens[pos];
    if (token === "(") {
      pos += 1;
      const value = parseOr();
      if (tokens[pos] === ")") pos += 1;
      return value;
    }
    pos += 1;
    if (!token) return false;
    if (token.includes("/")) {
      return token.split("/").every((part) => ALLOWED.has(part.trim()));
    }
    return ALLOWED.has(token.trim());
  }
  const result = parseOr();
  return result && pos === tokens.length;
}

function check(name, license) {
  if (!license) return { ok: false, reason: "missing license metadata" };
  const value = String(license).trim();
  const upper = value.toUpperCase();
  if (DENY_TOKENS.some((token) => upper.includes(token))) {
    return { ok: false, reason: `denied license token in "${value}"` };
  }
  if (!evaluateExpression(value)) {
    return { ok: false, reason: `license "${value}" is not in allowlist` };
  }
  return { ok: true, mpl: value.includes("MPL-2.0") };
}

const lockPath = join(process.cwd(), "package-lock.json");
if (!existsSync(lockPath)) {
  console.error("package-lock.json not found; run npm install first.");
  process.exit(1);
}
const lock = JSON.parse(readFileSync(lockPath, "utf8"));
const packages = lock.packages ?? {};

const failures = [];
const mpl = [];
let checked = 0;

for (const [relPath, entry] of Object.entries(packages)) {
  if (!relPath || entry.link) continue;
  if (entry.dev === true && !entry.name) {
    // dev packages are also scanned: build tooling is subject to the same policy.
  }
  let license = entry.license;
  if (!license) {
    const pkgJson = join(process.cwd(), relPath, "package.json");
    if (existsSync(pkgJson)) {
      try {
        license = JSON.parse(readFileSync(pkgJson, "utf8")).license;
      } catch {
        license = undefined;
      }
    }
  }
  const name = entry.name ?? relPath.replace(/^node_modules\//, "");
  checked += 1;
  const result = check(name, license);
  if (!result.ok) failures.push(`${name} (${relPath}): ${result.reason}`);
  else if (result.mpl) mpl.push(`${name} (${result.mpl ? license : ""})`);
}

if (mpl.length > 0) {
  console.log("MPL-2.0 npm packages (retain notices; do not modify):");
  for (const item of mpl) console.log(`  - ${item}`);
}
if (failures.length > 0) {
  console.error("Frontend license gate FAILED:");
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}
console.log(`Frontend license gate passed: ${checked} packages checked.`);
