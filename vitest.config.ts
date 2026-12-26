import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import path from "path";
import { fileURLToPath } from "url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  plugins: [react()],
  resolve: {
    // Folia modules under test use its `@` alias; root src does not, so this only
    // resolves imports coming from the folia/ sources the adapter tests load.
    alias: {
      "@": path.resolve(__dirname, "folia/src"),
      "@folia/folium-source-kit": path.resolve(__dirname, "folia/packages/folium-source-kit/src/index.ts"),
      "@folia/lyric-fallback": path.resolve(__dirname, "folia/packages/lyric-fallback/src/index.ts"),
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
    restoreMocks: true,
    clearMocks: true,
  },
});
