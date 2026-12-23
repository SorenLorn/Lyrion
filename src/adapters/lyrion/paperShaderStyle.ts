/**
 * Paper Shaders style CSP adapter (F1-C.1).
 *
 * Root cause: `@paper-design/shaders@0.0.80` injects its default stylesheet at
 * runtime as an inline element (`shader-mount.js`):
 *
 *   if (!ownerDocument.querySelector("style[data-paper-shader]")) {
 *     const styleElement = ownerDocument.createElement("style");
 *     styleElement.innerHTML = defaultStyle;
 *     styleElement.setAttribute("data-paper-shader", "");
 *     ownerDocument.head.prepend(styleElement);
 *   }
 *
 * The Tauri production CSP is `style-src 'self' 'unsafe-inline' 'nonce-…'`.
 * Once a nonce source is present, `'unsafe-inline'` is ignored, so an inline
 * `<style>` without the document nonce is refused and the shader canvas loses
 * its positioning rules.
 *
 * Fix (no CSP relaxation, no package patch): create that same element before
 * any `ShaderMount` is constructed, carrying the document CSP nonce and the
 * upstream default rules. The library then finds the marker and skips its own
 * injection. The rules below are a verbatim copy of `defaultStyle` from
 * `@paper-design/shaders@0.0.80` (the version is pinned exactly by
 * `^0.0.80` in package.json), so layer order, selectors and content are
 * unchanged.
 *
 * Outside a Tauri runtime this is a no-op: the library keeps injecting its own
 * element exactly as upstream does.
 */
import { isTauriRuntime } from "./runtime";

export const PAPER_SHADER_STYLE_SELECTOR = "style[data-paper-shader]";

/** Verbatim copy of `defaultStyle` in `@paper-design/shaders@0.0.80`. */
export const PAPER_SHADER_DEFAULT_STYLE = `@layer paper-shaders {
  :where([data-paper-shader]) {
    isolation: isolate;
    position: relative;

    & canvas {
      contain: strict;
      display: block;
      position: absolute;
      inset: 0;
      z-index: -1;
      width: 100%;
      height: 100%;
      border-radius: inherit;
      corner-shape: inherit;
    }
  }
}`;

export interface PaperShaderStyleResult {
  /** A marker already existed; nothing was created. */
  alreadyPresent: boolean;
  /** The marker element was created by this call. */
  created: boolean;
  /** The document CSP nonce was found and attached to the marker. */
  nonceApplied: boolean;
  /** The marker carries the upstream default rules. */
  hasInlineRules: boolean;
  /** Reason when nothing was installed. */
  skipped?: "no-document" | "not-tauri-runtime" | "no-csp-nonce" | "no-head";
}

/**
 * Read the response nonce from an existing nonced element. Chromium hides the
 * `nonce` content attribute after parsing but keeps the `nonce` IDL property,
 * which is the CSP-aware way to read it.
 */
export function readDocumentCspNonce(doc: Document): string | null {
  const candidates = doc.querySelectorAll<HTMLElement & { nonce?: string }>(
    "style[nonce], script[nonce]",
  );
  for (const candidate of Array.from(candidates)) {
    // In browsers that expose `element.nonce` it holds the live value even when
    // the content attribute is hidden/emptied. In environments that do not
    // (e.g. jsdom) the attribute is the only source.
    const idl = typeof candidate.nonce === "string" ? candidate.nonce : "";
    const attribute = candidate.getAttribute("nonce") ?? "";
    const value = idl.length > 0 ? idl : attribute;
    if (value.length > 0 && !value.startsWith("__TAURI_")) return value;
  }
  return null;
}

/**
 * Ensure `style[data-paper-shader]` exists before any Paper Shaders mount is
 * constructed. Only installs inside a Tauri runtime (where the CSP nonce
 * exists); the plain browser build keeps the upstream injection path.
 */
export function installPaperShaderStyleMarker(
  doc: Document | undefined = typeof document === "undefined" ? undefined : document,
  options: { force?: boolean } = {},
): PaperShaderStyleResult {
  if (!doc) {
    return {
      alreadyPresent: false,
      created: false,
      nonceApplied: false,
      hasInlineRules: false,
      skipped: "no-document",
    };
  }
  if (options.force !== true && !isTauriRuntime(doc.defaultView ?? undefined)) {
    return {
      alreadyPresent: false,
      created: false,
      nonceApplied: false,
      hasInlineRules: false,
      skipped: "not-tauri-runtime",
    };
  }
  if (doc.querySelector(PAPER_SHADER_STYLE_SELECTOR)) {
    return { alreadyPresent: true, created: false, nonceApplied: false, hasInlineRules: false };
  }

  const nonce = readDocumentCspNonce(doc);
  if (!nonce) {
    // Never replace upstream's injection with an element the CSP would refuse:
    // if the document nonce cannot be read, leave upstream behaviour untouched.
    return {
      alreadyPresent: false,
      created: false,
      nonceApplied: false,
      hasInlineRules: false,
      skipped: "no-csp-nonce",
    };
  }
  if (!doc.head) {
    return {
      alreadyPresent: false,
      created: false,
      nonceApplied: false,
      hasInlineRules: false,
      skipped: "no-head",
    };
  }

  const marker = doc.createElement("style") as HTMLStyleElement & { nonce?: string };
  marker.setAttribute("data-paper-shader", "");
  // Must be set before insertion; the attribute alone is hidden/ignored by
  // Chromium after parsing, so set both the attribute and the IDL property.
  marker.setAttribute("nonce", nonce);
  marker.nonce = nonce;
  marker.textContent = PAPER_SHADER_DEFAULT_STYLE;
  // Same insertion point as upstream (`head.prepend`) so cascade layer order
  // is unchanged.
  doc.head.prepend(marker);

  return {
    alreadyPresent: false,
    created: true,
    nonceApplied: nonce !== null,
    hasInlineRules: (marker.textContent ?? "").length > 0,
  };
}
