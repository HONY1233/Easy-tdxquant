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
    // useQuoteStream 用 window.location 拼 ws:// 地址。jsdom 默认是
    // http://localhost:3000，指着空气。指向本机演示实例，真实联调测试才能连上；
    // 用别的端口时传 ELTDX_LIVE_ORIGIN。假 socket 的用例不读 location。
    environmentOptions: {
      jsdom: {
        url: process.env.ELTDX_LIVE_ORIGIN ?? "http://127.0.0.1:8790",
      },
    },
    include: ["src/**/*.test.{ts,tsx}"],
    restoreMocks: true,
  },
});
