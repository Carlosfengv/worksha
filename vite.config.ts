import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { join } from "node:path";
import { fileURLToPath, URL } from "node:url";
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;
const testPort = process.env.LOCAL_AGENT_TEST_PORT;
const testing = /^\d+$/.test(testPort ?? "");
const scratch = process.env.LOCAL_AGENT_TEST_SCRATCH;

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [react(), tailwindcss()],
  cacheDir: testing
    ? scratch
      ? join(scratch, "vite")
      : `.work/vite-test-cache-${testPort}`
    : undefined,
  // Archived evidence is not an entry point. Keep cold dependency scans on
  // the shipped app and, during tests, the current interaction fixtures.
  optimizeDeps: {
    entries: testing ? ["index.html", "tests/frontend/*.html"] : ["index.html"],
  },
  resolve: {
    alias: [
      {
        find: "@",
        replacement: fileURLToPath(new URL("./src", import.meta.url)),
      },
      {
        find: /^shiki$/,
        replacement: fileURLToPath(
          new URL("./src/shared/lib/highlighting/shiki.ts", import.meta.url),
        ),
      },
      {
        find: /^shiki\/wasm$/,
        replacement: fileURLToPath(
          new URL("./src/shared/lib/highlighting/wasm.ts", import.meta.url),
        ),
      },
      {
        find: /^@shikijs\/themes\/(?!github-(?:light|dark)$).+$/,
        replacement: fileURLToPath(
          new URL(
            "./src/shared/lib/highlighting/theme-fallback.ts",
            import.meta.url,
          ),
        ),
      },
      {
        find: /^pdfjs-dist$/,
        replacement: fileURLToPath(
          new URL(
            "./src/shared/lib/highlighting/pdfjs-stub.ts",
            import.meta.url,
          ),
        ),
      },
    ],
  },

  build: {
    chunkSizeWarningLimit: 700,
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: "react-renderer",
              test: /\/node_modules\/(?:react-dom|scheduler)\//,
              includeDependenciesRecursively: false,
            },
          ],
        },
      },
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    // Test fixtures own their state; a dev-server reload must not reset it.
    hmr: testing
      ? false
      : host
        ? {
            protocol: "ws",
            host,
            port: 1421,
          }
        : undefined,
    watch: {
      // Generated Rust artifacts, capacity fixtures and archived evidence are
      // never frontend sources. Their writes must not trigger reloads or scans.
      ignored: [
        "**/src-tauri/**",
        "**/target/**",
        "**/.work/**",
        "**/output/**",
      ],
    },
  },
}));
