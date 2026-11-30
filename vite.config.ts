import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwind from "@tailwindcss/vite";
import path from "node:path";
export default defineConfig({
  plugins: [react(), tailwind()],
  resolve: { alias: { "@": path.resolve(__dirname, "src") } },
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**", "**/outputs/**"] },
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          // Keep a language's namespaces in one local request.
          const language = id.match(/\/src\/public\/locales\/([^/]+)\/[^/]+\.json$/)?.[1];
          if (language) return `locale-${language}`;
        },
      },
    },
  },
  test: { setupFiles: ["src/test/i18n.ts"] },
  clearScreen: false,
});
