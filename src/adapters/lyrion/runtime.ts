/**
 * Runtime detection helpers for the Lyrion adapter.
 *
 * Folia can still be served as a plain static web build (F1-A); the Tauri
 * facade is installed only inside a Tauri webview unless a test forces it.
 */
export type WindowWithTauri = Window & {
  __TAURI_INTERNALS__?: unknown;
  __TAURI__?: unknown;
  electron?: unknown;
};

export function isTauriRuntime(target: Window | undefined = typeof window === "undefined" ? undefined : window): boolean {
  if (!target) return false;
  const candidate = target as WindowWithTauri;
  return candidate.__TAURI_INTERNALS__ !== undefined || candidate.__TAURI__ !== undefined;
}
