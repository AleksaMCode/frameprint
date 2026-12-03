/// <reference types="vitest/config" />
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { playwright } from "@vitest/browser-playwright";
import { defineConfig } from "vite";

// Tauri loads the dev server on a fixed port and the built files from dist/.
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    // WebView2 (Windows) and WebKitGTK (Linux) both support ES2022.
    target: "es2022",
    // The licences of the packages bundled into the window, which
    // `cargo xtask package` adds to the third-party licence file.
    license: { fileName: ".vite/licenses.json" },
  },
  test: {
    projects: [
      {
        // Plain functions: fast, in Node.
        extends: true,
        test: {
          name: "unit",
          include: ["src/**/*.test.ts"],
          exclude: ["src/**/*.browser.test.ts"],
        },
      },
      {
        // The window's components, mounted in headless Chromium (driven by
        // Playwright) with the Rust side replaced by Tauri's IPC mocks.
        extends: true,
        test: {
          name: "browser",
          include: ["src/**/*.browser.test.ts"],
          setupFiles: ["src/test/setup.ts"],
          browser: {
            enabled: true,
            provider: playwright(),
            headless: true,
            instances: [{ browser: "chromium" }],
            viewport: { width: 1200, height: 780 },
          },
        },
      },
    ],
  },
});
