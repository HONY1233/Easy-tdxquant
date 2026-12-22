import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AlertsPanel } from "./alerts-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const alertsPayload = {
  trade_date: "2026-04-02",
  alerts: [
    {
      code: "gate_triggered",
      severity: "critical" as const,
      title: "硬门触发：H-HEAT-01 高风险硬门：炸板率",
      body: "炸板率 55 > 45，触发。触发时仅保留风险降低动作。",
      rule_id: "H-HEAT-01",
      citations: ["gate:H-HEAT-01", "rule:H-HEAT-01"],
    },
    {
      code: "data_incomplete",
      severity: "warning" as const,
      title: "数据不完整：缺失 1 个字段",
      body: "缺失字段：turnover_wan_yi；相关规则按 UNKNOWN/skipped 处理。",
      citations: ["field:turnover_wan_yi"],
    },
    {
      code: "phase_changed",
      severity: "info" as const,
      title: "阶段切换：冰点 → 修复",
      body: "前一交易日阶段为 冰点，当日为 修复（B1 试错）。",
      rule_id: "R-M-05",
      citations: ["rule:R-E-05", "rule:R-M-05"],
    },
  ],
  counts: { critical: 1, warning: 1, info: 1, total: 3 },
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  decision_digest: `sha256:${"b".repeat(64)}`,
  policy: {
    read_only: true,
    external_model: false,
    orders: false,
    delivery: "local_page_and_browser_notification",
    boundary: "本地规则事件提醒只读派生，不调用外部模型。",
  },
  disclaimer: "本提醒由本地确定性规则只读派生，不构成投资建议、不提供交易指令。",
};

function renderPanel() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <AlertsPanel date="2026-04-02" />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("AlertsPanel", () => {
  it("loads read-only rule alerts and disables browser notifications when unsupported", async () => {
    const calls: string[] = [];
    vi.stubGlobal("Notification", undefined);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        calls.push(String(input));
        return jsonResponse(alertsPayload);
      }),
    );

    renderPanel();
    expect(
      await screen.findByText("硬门触发：H-HEAT-01 高风险硬门：炸板率"),
    ).toBeTruthy();
    expect(calls).toContain("/api/decision/alerts?date=2026-04-02");
    expect(screen.getByText("严重 1")).toBeTruthy();
    expect(screen.getByText("提醒 1")).toBeTruthy();
    expect(screen.getByText("事件 1")).toBeTruthy();
    expect(screen.getByText("阶段切换：冰点 → 修复")).toBeTruthy();
    expect(screen.getByText("硬门 H-HEAT-01")).toBeTruthy();
    expect(screen.getByText("字段 turnover_wan_yi")).toBeTruthy();
    expect(screen.getByText(/只读，不写审计/)).toBeTruthy();
    expect(screen.getByText(/本提醒由本地确定性规则只读派生/)).toBeTruthy();
    const button = screen.getByRole("button", { name: "浏览器通知不可用" });
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });

  it("requests opt-in permission and emits one browser notification per decision digest", async () => {
    const notifications: { title: string; options?: NotificationOptions }[] = [];
    let permission: NotificationPermission = "default";
    const requestPermission = vi.fn(async () => {
      permission = "granted";
      return permission;
    });
    class FakeNotification {
      static get permission() {
        return permission;
      }
      static requestPermission = requestPermission;
      constructor(title: string, options?: NotificationOptions) {
        notifications.push({ title, options });
      }
    }
    vi.stubGlobal("Notification", FakeNotification);
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse(alertsPayload)),
    );

    renderPanel();
    await screen.findByText("硬门触发：H-HEAT-01 高风险硬门：炸板率");
    fireEvent.click(screen.getByRole("button", { name: "开启浏览器通知" }));

    await waitFor(() => expect(requestPermission).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(notifications).toHaveLength(1));
    expect(notifications[0].title).toContain("交易决策台提醒 · 2026-04-02");
    expect(notifications[0].options?.body).toContain("硬门触发");
    expect(notifications[0].options?.body).toContain("不构成交易指令");
    expect(
      await screen.findByRole("button", { name: "关闭浏览器通知" }),
    ).toBeTruthy();
    expect(window.localStorage.getItem("etdx.decision.alerts.notify")).toBe("1");
    expect(window.localStorage.getItem("etdx.decision.alerts.last_notified")).toBe(
      `${alertsPayload.trade_date}:${alertsPayload.decision_digest}`,
    );

    fireEvent.click(screen.getByRole("button", { name: "关闭浏览器通知" }));
    expect(await screen.findByRole("button", { name: "开启浏览器通知" })).toBeTruthy();
    expect(screen.getByText("已关闭浏览器通知（页面内提醒仍保留）")).toBeTruthy();
  });
});
