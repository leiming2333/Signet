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
      //
      // Editors and agent tooling write files atomically through hidden
      // `.<name>.<pid>.<uuid>.tmpdir` directories. A watcher that races one of
      // those gets EBUSY on Windows and Vite 7 rethrows it, killing the dev
      // server mid-session. They are transient by definition, so ignore them.
      ignored: [
        "**/src-tauri/**",
        "**/.dsh-ctx/**",
        "**/.workbuddy/**",
        "**/*.tmpdir/**",
        "**/.*.tmpdir/**",
        "**/*.tmp",
      ],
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
