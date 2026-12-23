// Dependency license gate for Lyrion frontend (M1).
// Reads package-lock.json and package metadata; uses the same standard
// allowlist as Folia-Research/architecture/DEPENDENCY_LICENSE_AUDIT.md.
//
// Approved exceptions are kept SEPARATE from the standard allowlist:
// - Unicode-3.0 (M0-D2): separate exception; every usage is reported.
// - BlueOak-1.0.0 (O-32, approved by owner): DEV-ONLY exception strictly for
//   the jsdom test dependency chain (currently jsdom -> lru-cache). It must
//   never appear on a production dependency and is never added to ALLOWED.
//   Any production use, or use by an unlisted package, fails this gate.

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { agplRegistryEntryFor } from "./agpl-license-registry.mjs";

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
  [
    "Unicode-3.0",
    {
      reason: "M0-D2 approved exception (ICU via url/idna); retain notices",
      devOnly: false,
      packages: null,
    },
  ],
  [
    "BlueOak-1.0.0",
    {
      reason:
        "O-32 approved dev-only exception: jsdom@31.3.0 test chain (lru-cache) and F1-A Tailwind build chain (graceful-fs); never enters runtime bundle",
      devOnly: true,
      packages: new Set(["lru-cache", "graceful-fs"]),
    },
  ],
  [
    "0BSD",
    {
      reason:
        "F1-A: Framer Motion runtime dependency tslib (0BSD permissive); exact package only",
      devOnly: false,
      packages: new Set(["tslib"]),
    },
  ],
  [
    "CC-BY-4.0",
    {
      reason:
        "F1-A: autoprefixer/browserslist build-time browser data caniuse-lite (CC-BY-4.0); dev-only, not bundled as runtime code",
      devOnly: true,
      packages: new Set(["caniuse-lite"]),
    },
  ],
]);

const DENY_TOKENS = ["GPL", "AGPL", "LGPL", "SSPL", "BUSL", "Proprietary"];

function exceptionAllowed(token, context) {
  const entry = APPROVED_EXCEPTIONS.get(token);
  if (!entry) return false;
  if (entry.devOnly && !context.devOnly) return false;
  if (entry.packages && !entry.packages.has(context.name)) return false;
  return true;
}

function evaluateExpression(expr, context) {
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
        .every(
          (part) =>
            ALLOWED.has(part.trim()) || exceptionAllowed(part.trim(), context),
        );
    }
    const trimmed = token.trim();
    return ALLOWED.has(trimmed) || exceptionAllowed(trimmed, context);
  }

  const result = parseOr();
  return result && pos === tokens.length;
}

function exceptionTokens(expr) {
  const normalized = expr.replace(/\s*\/\s*/g, " OR ");
  const tokens = normalized.match(/\(|\)|[A-Za-z0-9.+-]+/g) ?? [];
  return [
    ...new Set(
      tokens.filter((token) => APPROVED_EXCEPTIONS.has(token)),
    ),
  ];
}

function check(name, license, devOnly) {
  if (!license) return { ok: false, reason: "missing license metadata" };
  const value = String(license).trim();
  const upper = value.toUpperCase();
  // F1-A: AGPL remains denied by default. Only exact, auditable entries in
  // scripts/agpl-license-registry.mjs may pass, and they are reported below.
  const agplRegistered = agplRegistryEntryFor(name, value, devOnly);
  if (DENY_TOKENS.some((token) => upper.includes(token)) && !agplRegistered) {
    return { ok: false, reason: `denied license token in "${value}"` };
  }
  const context = { name, devOnly };
  if (agplRegistered) {
    return {
      ok: true,
      mpl: false,
      agpl: {
        token: value,
        reason: agplRegistered.reason,
        notice: agplRegistered.notice,
      },
      exceptions: [],
    };
  }
  if (!evaluateExpression(value, context)) {
    const restricted = exceptionTokens(value).filter((token) => {
      const entry = APPROVED_EXCEPTIONS.get(token);
      return entry && !exceptionAllowed(token, context);
    });
    if (restricted.length > 0) {
      return {
        ok: false,
        reason: `license "${value}" has exception(s) ${restricted.join(", ")} not allowed for package "${name}" (devOnly=${devOnly}); restricted exceptions are package/dev-only scoped`,
      };
    }
    return {
      ok: false,
      reason: `license "${value}" is not in allowlist or approved exceptions`,
    };
  }
  return {
    ok: true,
    mpl: value.includes("MPL-2.0"),
    exceptions: exceptionTokens(value).map((token) => ({
      token,
      devOnly: APPROVED_EXCEPTIONS.get(token)?.devOnly === true,
      reason: APPROVED_EXCEPTIONS.get(token)?.reason ?? "",
    })),
  };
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
const exceptionsUsed = [];
const agplRegisteredUsed = [];
let checked = 0;
let devOnlyChecked = 0;
let productionChecked = 0;

for (const [relPath, entry] of Object.entries(packages)) {
  if (!relPath || entry.link) continue;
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
  // Nested installs (e.g. node_modules/a/node_modules/b) have no lockfile
  // "name" field; normalize to the package name after the last node_modules.
  const name = entry.name ?? relPath.replace(/^node_modules\//, "").split("/node_modules/").pop();
  // npm marks packages reachable only from devDependencies with dev=true.
  // Missing/false means the package is part of the production tree.
  const devOnly = entry.dev === true;
  checked += 1;
  if (devOnly) devOnlyChecked += 1;
  else productionChecked += 1;
  const result = check(name, license, devOnly);
  if (!result.ok) failures.push(`${name} (${relPath}): ${result.reason}`);
  else {
    if (result.mpl) mpl.push(`${name} (${license})`);
    if (result.agpl) {
      agplRegisteredUsed.push(
        `${name} (${result.agpl.token}) — registered AGPL package [${devOnly ? "dev-only" : "runtime"}] ${result.agpl.reason}; notice: ${result.agpl.notice}`,
      );
    }
    for (const ex of result.exceptions) {
      exceptionsUsed.push(
        `${name} (${license}) — ${ex.token} [${ex.devOnly ? "dev-only" : "global exception"}] ${ex.reason}`,
      );
    }
  }
}

if (mpl.length > 0) {
  console.log("MPL-2.0 npm packages (retain notices; do not modify):");
  for (const item of mpl) console.log(`  - ${item}`);
}
if (exceptionsUsed.length > 0) {
  console.log("Approved license exceptions used in npm (separate entries):");
  for (const item of exceptionsUsed) console.log(`  - ${item}`);
}
if (agplRegisteredUsed.length > 0) {
  console.log("Registered AGPL npm packages (F1-A; see scripts/agpl-license-registry.mjs):");
  for (const item of agplRegisteredUsed) console.log(`  - ${item}`);
}
if (failures.length > 0) {
  console.error("Frontend license gate FAILED:");
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}
console.log(
  `Frontend license gate passed: ${checked} packages checked (${productionChecked} runtime/other, ${devOnlyChecked} dev-only).`,
);
