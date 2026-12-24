import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { GateStrip } from "./gate-strip";
import type { WorkbenchGate } from "@/api/workbench";

afterEach(() => cleanup());

const gates: WorkbenchGate[] = [
  {
    id: "G1",
    name: "数据就绪",
    status: "ready",
    readiness: "3/3 数据集正常",
    gap: null,
    missing: [],
    upstream: [],
    action: { label: "查看数据", route: "/data" },
  },
  {
    id: "G2",
    name: "事实对齐",
    status: "partial",
    readiness: "T1 2 条 · 指数 0 条",
    gap: "上证指数日线缺失，指数相关硬门会标记跳过",
    missing: ["index_daily_bars"],
    upstream: ["G1"],
    action: { label: "补事实", route: "/decision?tab=data" },
  },
  {
    id: "G3",
    name: "规则判定",
    status: "gated",
    readiness: "尚未计算",
    gap: "等待 G2 事实对齐：上证指数日线缺失",
    missing: ["G2"],
    upstream: ["G2"],
    action: { label: "查看今日规则", route: "/decision" },
  },
];

describe("GateStrip", () => {
  it("renders every gate with readiness, gap and status", () => {
    render(<GateStrip gates={gates} />);
    expect(screen.getByRole("region", { name: "阶段门控" })).toBeTruthy();
    expect(screen.getByText("数据就绪")).toBeTruthy();
    expect(screen.getByText("3/3 数据集正常")).toBeTruthy();
    expect(screen.getByText("上证指数日线缺失，指数相关硬门会标记跳过")).toBeTruthy();
    expect(screen.getByText("等待 G2 事实对齐：上证指数日线缺失")).toBeTruthy();
  });

  it("disables downstream actions when a gate is gated and still shows why", () => {
    const { container } = render(<GateStrip gates={gates} />);
    const g3 = container.querySelector('[data-gate="G3"]');
    expect(g3?.getAttribute("data-status")).toBe("gated");
    const disabled = screen.getByRole("button", { name: "等待上游" }) as HTMLButtonElement;
    expect(disabled.disabled).toBe(true);
    expect(screen.queryByRole("link", { name: "查看今日规则" })).toBeNull();
  });

  it("renders ready links and an honest empty state", () => {
    render(<GateStrip gates={gates} />);
    const link = screen.getByRole("link", { name: "查看数据" });
    expect(link.getAttribute("href")).toBe("#/data");

    cleanup();
    render(<GateStrip gates={[]} />);
    expect(screen.getByText("还没有门控状态")).toBeTruthy();
  });
});
