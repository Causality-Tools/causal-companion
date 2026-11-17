import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { graph3dPolicy } from "./graph3d-policy";
import { look } from "./look-plugin";

// The window is served by Tauri; Vite only builds it, or serves it on a fixed port for `cargo tauri dev`.
export default defineConfig({
  // graph3dPolicy: the 3D graph's libraries made to draw under the app's content security policy (S291).
  plugins: [react(), look(), graph3dPolicy()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { target: "es2022", sourcemap: false },
  test: { environment: "jsdom", globals: true, setupFiles: ["./src/testSetup.ts"] },
});
