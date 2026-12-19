// 端口目录：一次拿到网关方法、MCP 工具、控制台 REST/WS 与已知缺口。
// 计数由后端注册表生成，前端只做筛选，不自行估算总数。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";
import type { CatalogPayload } from "@/lib/types";

export function useCatalog() {
  return useQuery({
    queryKey: ["catalog"],
    queryFn: () => get<CatalogPayload>("/api/catalog"),
    staleTime: 60_000,
  });
}
