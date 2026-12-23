import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AskPanel } from "./ask-panel";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

const vetoResponse = {
  question: "2026-04-02 为什么被否决？",
  intent: "veto" as const,
  answer:
    "2026-04-02 方向 Veto：无 veto（tier=none）；否决动作：无；方向=赚钱：veto = ∅。\n强信号：未成立（方向=赚钱：方向 veto 为空）。",
  citations: ["field:big_loss_count", "field:prev_limit_premium", "rule:R-E-04"],
  trade_date: "2026-04-02",
  rule_ids: [],
  rule_version: "rules-2026-12-20.1",
  param_version: "params-2026-12-20.1",
  decision_digest: `sha256:${"b".repeat(64)}`,
  policy: {
    read_only: true,
    external_model: false,
    orders: false,
    boundary:
      "本地受限只读问答：只解析固定意图并引用规则目录/已落库决策；不调用外部模型，不改事实/规则/参数/门控，不构成投资建议，不下单。",
  },
  disclaimer:
    "本回答由本地确定性规则与已落库数据生成，仅解释规则输出与证据缺口，不调用外部模型、不预测行情、不构成投资建议、不提供交易指令。",
};

const gapsResponse = {
  ...vetoResponse,
  question: "有哪些证据缺口？",
  intent: "gaps" as const,
  answer:
    "2026-04-02 证据缺口：R-M-04（missing_index_context）：缺少上证指数日线；缺失字段：无缺失字段。\n人工红线（退潮期、连板断层、题材一日游）未编码为判定式，需人工核对；跳过/缺失不默认通过，未知约束只减不增。",
  citations: ["manual:red_lines", "rule:R-M-04", "skipped:R-M-04"],
};

function renderPanel(date = "2026-04-02") {  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <AskPanel date={date} />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("AskPanel", () => {
  it("submits a question with the selected date and renders answer, citations and policy", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: false, ready: false, provider: "openai_compatible" });
        }
        if (url === "/api/decision/ask" && method === "POST") {
          return jsonResponse(vetoResponse);
        }
        return jsonResponse({}, 404);
      }),
    );

    renderPanel();
    const input = screen.getByLabelText(/问题（支持日期/);
    fireEvent.change(input, { target: { value: "2026-04-02 为什么被否决？" } });
    fireEvent.click(screen.getByRole("button", { name: "提问" }));

    await waitFor(() =>
      expect(calls.filter((call) => call.method === "POST")).toHaveLength(1),
    );
    const post = calls.find((call) => call.method === "POST");
    expect(post).toEqual({
      url: "/api/decision/ask",
      method: "POST",
      body: { question: "2026-04-02 为什么被否决？", date: "2026-04-02" },
    });

    expect(await screen.findByText(/否决动作：无/)).toBeTruthy();
    expect(screen.getByText("方向 Veto")).toBeTruthy();
    expect(screen.getByText("规则 R-E-04")).toBeTruthy();
    expect(screen.getByText("字段 prev_limit_premium")).toBeTruthy();
    expect(screen.getByText(/read_only=true · external_model=false · orders=false/)).toBeTruthy();
    expect(screen.getByText(/不调用外部模型、不预测行情/)).toBeTruthy();
  });

  it("sends the external provider only when the checkbox is enabled", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    const llmResponse = {
      ...vetoResponse,
      intent: "llm" as const,
      provider: "openai_compatible",
      answer: "外部模型只读回答，引用本地规则证据。",
      policy: {
        ...vetoResponse.policy,
        external_model: true,
        boundary: "只读外部模型问答",
      },
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: true, ready: true, provider: "openai_compatible", model: "mock" });
        }
        if (url === "/api/decision/ask" && method === "POST") {
          return jsonResponse(llmResponse);
        }
        return jsonResponse({}, 404);
      }),
    );

    renderPanel("2026-04-02");
    fireEvent.change(screen.getByLabelText(/问题（支持日期/), {
      target: { value: "2026-04-02 的决策是什么？" },
    });
    fireEvent.click(screen.getByLabelText("使用外部模型"));
    fireEvent.click(screen.getByRole("button", { name: "提问" }));

    await waitFor(() =>
      expect(calls.filter((call) => call.method === "POST")).toHaveLength(1),
    );
    const post = calls.find((call) => call.method === "POST");
    expect(post).toEqual({
      url: "/api/decision/ask",
      method: "POST",
      body: {
        question: "2026-04-02 的决策是什么？",
        date: "2026-04-02",
        provider: "openai_compatible",
      },
    });
    expect(await screen.findByText("外部模型问答")).toBeTruthy();
    expect(await screen.findByText(/external_model=true/)).toBeTruthy();
  });

  it("runs an example directly and omits date when no date context is selected", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        const body = init?.body ? JSON.parse(String(init.body)) : undefined;
        calls.push({ url, method, body });
        if (url === "/api/decision/llm") {
          return jsonResponse({ enabled: false, ready: false, provider: "openai_compatible" });
        }
        if (url === "/api/decision/ask" && method === "POST") {
          return jsonResponse(gapsResponse);
        }
        return jsonResponse({}, 404);
      }),
    );

    renderPanel("");
    fireEvent.click(screen.getByRole("button", { name: "有哪些证据缺口？" }));

    await waitFor(() =>
      expect(calls.filter((call) => call.method === "POST")).toHaveLength(1),
    );
    const post = calls.find((call) => call.method === "POST");
    expect(post).toEqual({
      url: "/api/decision/ask",
      method: "POST",
      body: { question: "有哪些证据缺口？" },
    });
    expect(await screen.findByText(/R-M-04（missing_index_context）/)).toBeTruthy();
    expect(screen.getByText("证据缺口")).toBeTruthy();
    expect(screen.getByText("跳过 R-M-04")).toBeTruthy();
    expect(screen.getByText("人工红线（未编码）")).toBeTruthy();
  });
});
