// Auditable registry of AGPL-licensed npm packages accepted for the Lyrion
// frontend after the Folia Major migration (owner accepted AGPL-3.0).
//
// This is intentionally NOT a blanket AGPL allowlist: only exact package names
// and allowed license expressions listed here pass the gate. Every entry must
// point to a notice entry in the repository. Any unregistered AGPL package
// still fails scripts/check-licenses.mjs.

export const AGPL_REGISTERED_PACKAGES = [
  {
    name: "@applemusic-like-lyrics/ttml",
    allowedLicenses: ["AGPL-3.0-only", "AGPL-3.0"],
    devOnly: false,
    reason:
      "Folia Major frontend TTML lyric parser (src/utils/lyrics/parserCore.ts); F1-A import, owner accepted AGPL-3.0",
    notice: "folia/THIRD_PARTY_NOTICES.md",
  },
];

export function agplRegistryEntryFor(name, license, devOnly) {
  return AGPL_REGISTERED_PACKAGES.find((entry) => {
    if (entry.name !== name) return false;
    if (entry.devOnly !== devOnly) return false;
    return entry.allowedLicenses.includes(String(license ?? "").trim());
  });
}
