import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Spike S4 (S084) only: builds spike/index.html into dist-spike, which the editor-spike example serves.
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
  },
});
