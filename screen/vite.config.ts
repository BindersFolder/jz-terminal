import { defineConfig } from "vitest/config";

// The build goes into dist/, which the Rust web crate embeds in the program.
export default defineConfig({
  build: { outDir: "dist", emptyOutDir: true, assetsInlineLimit: 0, sourcemap: false },
  // Two builds side by side slow the longest tests past the 5 seconds they have by default.
  test: { environment: "jsdom", setupFiles: ["tests/setup.ts"], testTimeout: 30_000 },
});
