import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { App } from "@/app";
import "@/theme.css";

// 主题先于首屏渲染落到 html 上，避免浅色闪一帧。默认跟随深色值班台。
let initialTheme: "dark" | "light" = "dark";
try {
  if (window.localStorage.getItem("etdx.theme") === "light") initialTheme = "light";
} catch {
  // 本地存储不可用时按默认深色启动。
}
document.documentElement.dataset.theme = initialTheme;

const queryClient = new QueryClient({
  defaultOptions: { queries: { refetchIntervalInBackground: false, retry: 1 } },
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <App />
    </QueryClientProvider>
  </StrictMode>,
);
