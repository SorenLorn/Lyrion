/**
 * Remote cover/avatar URL proxy for online sources.
 *
 * The Tauri WebView's CSP allows images only from `'self'`, `data:`, `blob:`
 * and the `lyrion-cover` custom scheme (`http://lyrion-cover.localhost` on
 * Windows). Online providers return remote platform CDN URLs; rewriting them
 * here routes every image through the Rust cover proxy
 * (`lyrion-providers::cover`), which only fetches allowlisted music-platform
 * hosts.
 */
export const ONLINE_COVER_PROXY_ORIGIN = "http://lyrion-cover.localhost";

export function onlineCoverProxyUrl(url: string | null | undefined): string | undefined {
  if (typeof url !== "string") return undefined;
  const trimmed = url.trim();
  if (!trimmed) return undefined;
  if (
    trimmed.startsWith("data:") ||
    trimmed.startsWith("blob:") ||
    trimmed.startsWith(ONLINE_COVER_PROXY_ORIGIN)
  ) {
    return trimmed;
  }
  return `${ONLINE_COVER_PROXY_ORIGIN}/online?url=${encodeURIComponent(trimmed)}`;
}
