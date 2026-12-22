import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

// P1-3 validation build config (temporary, untracked): builds the production
// M1 shell AND the standalone desktop-validation page into dist so the
// production-style binary can serve both without a dev server.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("../../index.html", import.meta.url)),
        p13: fileURLToPath(new URL("./web/p13.html", import.meta.url)),
      },
    },
  },
});
