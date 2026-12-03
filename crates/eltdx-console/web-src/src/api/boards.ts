// 真实板块：分类列表与成分股。
//
// 数据由控制台后端从 TDX 板块资源解码（`infoharbor_block.dat`），
// 当前可用的分类只有概念与风格；行业/地区需要本地通达信定义文件，HQ 不提供。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export type BoardCategory = "概念" | "风格";

export interface BoardItem {
  code: string;
  name: string;
  change_pct: number | null;
}

export function useBoards(category: BoardCategory, keyword: string, enabled: boolean) {
  const query = keyword.trim();
  return useQuery({
    queryKey: ["boards", category, query],
    queryFn: () =>
      get<{ category: string; items: BoardItem[] }>(
        `/api/boards?category=${encodeURIComponent(category)}&limit=300${
          query ? `&q=${encodeURIComponent(query)}` : ""
        }`,
      ),
    staleTime: 600_000,
    enabled,
  });
}

export function useBoardMembers(code: string | null) {
  return useQuery({
    queryKey: ["board-members", code],
    queryFn: () =>
      get<{ code: string; name?: string; items: string[] }>(`/api/boards/${code}/members`),
    staleTime: 600_000,
    enabled: code !== null,
  });
}
