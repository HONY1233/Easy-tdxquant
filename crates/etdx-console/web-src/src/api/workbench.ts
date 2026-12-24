// 工作台门控：G1–G5 的阶段状态由后端按真实落库数据计算。
// 前端只负责展示，不在客户端推断“通过”。
import { useQuery } from "@tanstack/react-query";
import { get } from "@/lib/api-client";

export type GateStatus = "ready" | "partial" | "blocked" | "gated" | "unknown";

export interface WorkbenchGateAction {
  label: string;
  route: string;
}

export interface WorkbenchGate {
  id: string;
  name: string;
  status: GateStatus;
  readiness: string;
  gap: string | null;
  missing: string[];
  upstream: string[];
  action: WorkbenchGateAction | null;
}

export interface WorkbenchGatesPayload {
  source: string;
  generated_at: string;
  trade_date: string | null;
  rule_version: string;
  gates: WorkbenchGate[];
}

export function useWorkbenchGates() {
  return useQuery({
    queryKey: ["workbench", "gates"],
    queryFn: () => get<WorkbenchGatesPayload>("/api/workbench/gates"),
    staleTime: 15_000,
    refetchInterval: 30_000,
  });
}
