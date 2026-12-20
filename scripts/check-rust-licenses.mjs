// Dependency license gate for Lyrion (M0).
// Standard allowlist follows Folia-Research/architecture/DEPENDENCY_LICENSE_AUDIT.md.
// MPL-2.0 is allowed only as a notice/source-availability obligation; this script
// reports MPL packages separately and never hides disallowed licenses.
//
// M0-D2: Unicode-3.0 is a SEPARATE approved license exception for ICU crates
// pulled transitively via url/idna. It is intentionally NOT merged into the
// standard allowlist; every usage is reported for THIRD_PARTY_NOTICES.

import { execFileSync } from "node:child_process";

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

const APPROVED_EXCEPTIONS = new Map([
  ["Unicode-3.0", "M0-D2 approved exception (ICU via url/idna); retain notices"],
]);

const DENY_TOKENS = ["GPL", "AGPL", "LGPL", "SSPL", "BUSL", "Proprietary"];

function evaluateExpression(expr) {
  // Normalize legacy SPDX slash syntax (e.g. "MIT/Apache-2.0") to OR.
  const normalized = expr.replace(/\s*\/\s*/g, " OR ");
  const tokens = normalized.match(/\(|\)|[A-Za-z0-9.+-]+/g) ?? [];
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
      return token
        .split("/")
        .every((part) => ALLOWED.has(part.trim()) || APPROVED_EXCEPTIONS.has(part.trim()));
    }
    return ALLOWED.has(token.trim()) || APPROVED_EXCEPTIONS.has(token.trim());
  }

  const result = parseOr();
  return result && pos === tokens.length;
}

function exceptionTokens(expr) {
  const normalized = expr.replace(/\s*\/\s*/g, " OR ");
  const tokens = normalized.match(/[A-Za-z0-9.+-]+/g) ?? [];
  return [...new Set(tokens.filter((token) => APPROVED_EXCEPTIONS.has(token)))];
}

function checkLicense(name, license) {
  if (!license) {
    return { ok: false, reason: "missing license metadata" };
  }
  const normalized = String(license).trim();
  const upper = normalized.toUpperCase();
  if (DENY_TOKENS.some((token) => upper.includes(token))) {
    return { ok: false, reason: `denied license token in "${normalized}"` };
  }
  if (!evaluateExpression(normalized)) {
    return { ok: false, reason: `license "${normalized}" is not in allowlist or approved exceptions` };
  }
  return {
    ok: true,
    mpl: normalized.includes("MPL-2.0"),
    exceptions: exceptionTokens(normalized),
  };
}

const meta = JSON.parse(
  execFileSync("cargo", ["metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
    maxBuffer: 64 * 1024 * 1024,
  }),
);

const packages = meta.packages
  .filter((pkg) => pkg.source && pkg.source.startsWith("registry+"))
  .sort((a, b) => a.name.localeCompare(b.name));

const failures = [];
const mpl = [];
const exceptionsUsed = [];

for (const pkg of packages) {
  const result = checkLicense(pkg.name, pkg.license);
  if (!result.ok) {
    failures.push(`${pkg.name} ${pkg.version}: ${result.reason}`);
  } else {
    if (result.mpl) mpl.push(`${pkg.name} ${pkg.version} (${pkg.license})`);
    if (result.exceptions.length > 0) {
      exceptionsUsed.push(`${pkg.name} ${pkg.version} (${pkg.license})`);
    }
  }
}

if (mpl.length > 0) {
  console.log("MPL-2.0 packages (retain notices + source availability; do not modify):");
  for (const item of mpl) console.log(`  - ${item}`);
}
if (exceptionsUsed.length > 0) {
  console.log("Approved license exceptions used (M0-D2; keep full notices):");
  for (const item of exceptionsUsed) console.log(`  - ${item}`);
}

if (failures.length > 0) {
  console.error("Rust license gate FAILED:");
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}

console.log(`Rust license gate passed: ${packages.length} registry packages checked.`);
