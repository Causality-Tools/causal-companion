import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { look } from "./look-plugin";

// The window is served by Tauri; Vite only builds it, or serves it on a fixed port for `cargo tauri dev`.
export default defineConfig({
  plugins: [react(), look()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { target: "es2022", sourcemap: false },
  test: { environment: "jsdom", globals: true, setupFiles: ["./src/testSetup.ts"] },
});
