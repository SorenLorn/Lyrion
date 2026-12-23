import { afterEach, describe, expect, it } from "vitest";
import {
  PAPER_SHADER_DEFAULT_STYLE,
  PAPER_SHADER_STYLE_SELECTOR,
  installPaperShaderStyleMarker,
  readDocumentCspNonce,
} from "./paperShaderStyle";
import type { WindowWithTauri } from "./runtime";

afterEach(() => {
  for (const marker of Array.from(document.querySelectorAll(PAPER_SHADER_STYLE_SELECTOR))) {
    marker.remove();
  }
  for (const element of Array.from(document.querySelectorAll("[data-test-nonce]"))) {
    element.remove();
  }
  delete (window as WindowWithTauri).__TAURI_INTERNALS__;
});

describe("readDocumentCspNonce", () => {
  it("reads the nonce IDL property from a nonced element", () => {
    const style = document.createElement("style") as HTMLStyleElement & { nonce?: string };
    style.setAttribute("data-test-nonce", "true");
    style.nonce = "abc123";
    document.head.appendChild(style);
    expect(readDocumentCspNonce(document)).toBe("abc123");
  });

  it("returns null when no nonced element exists", () => {
    expect(readDocumentCspNonce(document)).toBeNull();
  });

  it("ignores unreplaced Tauri nonce tokens", () => {
    const style = document.createElement("style");
    style.setAttribute("data-test-nonce", "true");
    style.setAttribute("nonce", "__TAURI_STYLE_NONCE__");
    document.head.appendChild(style);
    expect(readDocumentCspNonce(document)).toBeNull();
  });
});

describe("installPaperShaderStyleMarker", () => {
  it("does nothing outside a Tauri runtime", () => {
    const result = installPaperShaderStyleMarker(document);
    expect(result).toMatchObject({ created: false, skipped: "not-tauri-runtime" });
    expect(document.querySelector(PAPER_SHADER_STYLE_SELECTOR)).toBeNull();
  });

  it("creates a nonce-carrying marker with the upstream rules in a Tauri runtime", () => {
    const nonced = document.createElement("style") as HTMLStyleElement & { nonce?: string };
    nonced.setAttribute("data-test-nonce", "true");
    nonced.nonce = "nonce-value";
    document.head.appendChild(nonced);
    (window as WindowWithTauri).__TAURI_INTERNALS__ = {};

    const result = installPaperShaderStyleMarker(document);
    expect(result).toMatchObject({ created: true, nonceApplied: true, hasInlineRules: true });

    const marker = document.querySelector(PAPER_SHADER_STYLE_SELECTOR) as HTMLStyleElement & {
      nonce?: string;
    };
    expect(marker).not.toBeNull();
    expect(marker.nonce).toBe("nonce-value");
    expect(marker.getAttribute("nonce")).toBe("nonce-value");
    expect(marker.textContent).toBe(PAPER_SHADER_DEFAULT_STYLE);
    // Same insertion point as upstream: first child of <head>.
    expect(document.head.firstElementChild).toBe(marker);
  });

  it("leaves upstream injection untouched when no document nonce exists", () => {
    (window as WindowWithTauri).__TAURI_INTERNALS__ = {};
    const result = installPaperShaderStyleMarker(document);
    expect(result).toMatchObject({ created: false, skipped: "no-csp-nonce" });
    expect(document.querySelector(PAPER_SHADER_STYLE_SELECTOR)).toBeNull();
  });

  it("is idempotent and never replaces an existing marker", () => {
    const nonced = document.createElement("style") as HTMLStyleElement & { nonce?: string };
    nonced.setAttribute("data-test-nonce", "true");
    nonced.nonce = "nonce-value";
    document.head.appendChild(nonced);
    (window as WindowWithTauri).__TAURI_INTERNALS__ = {};
    const first = installPaperShaderStyleMarker(document);
    const second = installPaperShaderStyleMarker(document);
    expect(first.created).toBe(true);
    expect(second).toMatchObject({ alreadyPresent: true, created: false });
    expect(document.querySelectorAll(PAPER_SHADER_STYLE_SELECTOR)).toHaveLength(1);
  });

  it("keeps the upstream default rules verbatim", () => {
    expect(PAPER_SHADER_DEFAULT_STYLE).toContain("@layer paper-shaders {");
    expect(PAPER_SHADER_DEFAULT_STYLE).toContain(":where([data-paper-shader])");
    expect(PAPER_SHADER_DEFAULT_STYLE).toContain("contain: strict;");
    expect(PAPER_SHADER_DEFAULT_STYLE).toContain("z-index: -1;");
    expect(PAPER_SHADER_DEFAULT_STYLE).toContain("corner-shape: inherit;");
  });
});
