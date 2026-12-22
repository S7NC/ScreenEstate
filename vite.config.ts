import { defineConfig } from "vitest/config";
import vue from "@vitejs/plugin-vue";

export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  optimizeDeps: { entries: ["index.html"] },
  server: { host: "127.0.0.1", port: 1420, strictPort: true },
  build: { target: ["es2022", "safari15"] },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.ts"],
    restoreMocks: true,
  },
});
