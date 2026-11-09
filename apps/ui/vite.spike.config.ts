import { resolve } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Spikes S4 (S084) and S173 only: builds spike/index.html and spike/caret.html into dist-spike, which the
// editor-spike example serves (CC_SPIKE_PAGE picks the page).
export default defineConfig({
  root: "spike",
  base: "./",
  plugins: [react()],
  clearScreen: false,
  build: {
    target: "es2022",
    sourcemap: false,
    outDir: "../dist-spike",
    emptyOutDir: true,
    rollupOptions: {
      input: { index: resolve(import.meta.dirname, "spike/index.html"), caret: resolve(import.meta.dirname, "spike/caret.html") },
    },
  },
});
