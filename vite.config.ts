import { resolve } from "node:path";

import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      // `.dsh-ctx` holds handoff logs and screenshots that Windows keeps locked;
      // watching them crashed the dev server with EBUSY.
      ignored: ["**/src-tauri/**", "**/.dsh-ctx/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_"],
  build: {
    target: "es2022",
    minify: "esbuild",
    rollupOptions: {
      // Multiple HTML entries. Without this, Vite only builds `index.html` and
      // the standalone `workspace.html` / `runtime.html` modules exist in dev but
      // are missing from a production build.
      input: {
        index: resolve(__dirname, "index.html"),
        workspace: resolve(__dirname, "workspace.html"),
        runtime: resolve(__dirname, "runtime.html"),
      },
      output: {
        manualChunks: {
          xterm: ["@xterm/xterm", "@xterm/addon-fit"],
          react: ["react", "react-dom"],
        },
      },
    },
  },
});
