import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vitest/config";

// 单独一份配置，而不是往 vite.config.ts 里塞 test 字段：
// 生产构建不需要 vitest，让它完全不碰构建路径。
export default defineConfig({
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    restoreMocks: true,
  },
});
