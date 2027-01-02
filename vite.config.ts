import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// `npm run web` puts the real engine behind /api.
const engine = `http://127.0.0.1:${process.env.MOUNTLI_PORT ?? 8717}`;

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    // A phone or an emulator reaches the development server through this address. Tauri sets it.
    host: process.env.TAURI_DEV_HOST || "127.0.0.1",
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/crates/**", "**/docs/**", "**/src-tauri/**", "**/target/**"] },
    proxy: { "/api": engine },
  },
  build: { target: ["es2022", "safari16"] },
  // The tests read English, whatever this computer speaks.
  test: { include: ["src/**/*.test.ts"], setupFiles: ["tests/unit/english.ts"] },
});
