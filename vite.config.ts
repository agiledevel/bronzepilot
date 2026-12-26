import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  // Tailwind must run before Svelte so component styles can use its directives.
  plugins: [tailwindcss(), svelte()],

  clearScreen: false,
  // The lazy Diagnostics page hides its editor, terminal, and chart dependencies
  // from the initial dependency crawl. In development, discovery on first use can
  // reload an open page mid-operation. Prebundle these dependencies while
  // keeping their browser imports lazy.
  optimizeDeps: {
    include: [
      "monaco-editor/editor/editor.api",
      "monaco-editor/editor/editor.worker",
      "yaml",
      "@xterm/addon-fit",
      "@xterm/xterm",
      "uplot",
    ],
  },
  server: { host: "127.0.0.1", port: 1420, strictPort: true },
  // No `manualChunks` rule: forcing Monaco into a named chunk also captured the
  // Vite preload helper, which the entry imports, so the built document
  // preloaded the whole 2.7 MB editor before first use (F6-B12). Vite's default
  // dynamic-import chunking keeps that boundary, and `pnpm production:check`
  // fails if the shell document preloads or names a lazy chunk again.
  build: {
    target: ["es2022", "chrome111", "safari16.4"],
  },
});
