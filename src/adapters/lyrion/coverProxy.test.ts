import { describe, expect, it } from "vitest";
import { ONLINE_COVER_PROXY_ORIGIN, onlineCoverProxyUrl } from "./coverProxy";

describe("online cover proxy", () => {
  it("rewrites remote cover urls through the lyrion-cover protocol", () => {
    const source = "https://p1.music.126.net/a.jpg?param=300y300";
    expect(onlineCoverProxyUrl(source)).toBe(
      `${ONLINE_COVER_PROXY_ORIGIN}/online?url=${encodeURIComponent(source)}`,
    );
  });

  it("leaves data, blob and already proxied urls unchanged", () => {
    expect(onlineCoverProxyUrl("data:image/png;base64,abc")).toBe("data:image/png;base64,abc");
    expect(onlineCoverProxyUrl("blob:http://localhost/1")).toBe("blob:http://localhost/1");
    const already = `${ONLINE_COVER_PROXY_ORIGIN}/online?url=x`;
    expect(onlineCoverProxyUrl(already)).toBe(already);
  });

  it("returns undefined for empty or missing urls", () => {
    expect(onlineCoverProxyUrl(undefined)).toBeUndefined();
    expect(onlineCoverProxyUrl(null)).toBeUndefined();
    expect(onlineCoverProxyUrl("   ")).toBeUndefined();
  });
});
