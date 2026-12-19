// 实时演示用的代码来源：示例 / 自选 / 全部 A 股（按容量截取）。
import { useQuery } from "@tanstack/react-query";
import { rpcCall } from "@/api/platform";

/** 演示用的 5 只常见标的：沪深各两只 + 创业板一只。 */
export const DEMO_CODES = ["sh600519", "sz000001", "sh600036", "sz300750", "sh601318"];

export function useAllAShares(enabled: boolean) {
  return useQuery({
    queryKey: ["all-a-shares"],
    queryFn: async () => {
      const payload = (await rpcCall("codes.a_shares", {})) as {
        result?: unknown;
      } | null;
      const list = Array.isArray(payload) ? payload : payload?.result;
      if (!Array.isArray(list)) return [];
      return list.filter((item): item is string => typeof item === "string");
    },
    enabled,
    staleTime: 60 * 60 * 1000,
  });
}
