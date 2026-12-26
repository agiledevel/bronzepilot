import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests/e2e",
  // Every test owns its page and mock transport, so tests within a file may
  // overlap; otherwise the longest file sets the duration of the whole run.
  fullyParallel: true,
  use: { baseURL: "http://127.0.0.1:1420", trace: "retain-on-failure" },
  webServer: { command: "pnpm dev", url: "http://127.0.0.1:1420", reuseExistingServer: false },
});
