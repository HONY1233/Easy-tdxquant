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

  it("shows local stock facts summary and stock citations without external model", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    const stockResponse = {
      ...vetoResponse,
      question: "000034 有哪些本地事实？",
      intent: "stock" as const,
      answer:
        "本地只读个股事实（仅引用已落库数据，缺失/仅原始行不补值，不构成投资建议）：\n个股 000034（as_of 2026-04-02）：\n[stock:000034:profile:latest] 公司概况 名称=测试公司 | source=f10.company_profile fetched_at=2026-04-02T01:00:00Z run_id=7",
      citations: ["stock:000034:profile:latest"],
      trade_date: "2026-04-02",
      stock_codes: ["000034"],
      as_of_date: "2026-04-02",
      stock_items: 1,
      missing_sections: 2,
      raw_only_sections: 1,
      policy: { ...vetoResponse.policy },
    };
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
          return jsonResponse(stockResponse);
        }
        return jsonResponse({}, 404);
      }),
    );

    renderPanel("2026-04-02");
    fireEvent.change(screen.getByLabelText(/问题（支持日期/), {
      target: { value: "000034 有哪些本地事实？" },
    });
    fireEvent.click(screen.getByRole("button", { name: "提问" }));

    await waitFor(() => expect(calls.filter((call) => call.method === "POST")).toHaveLength(1));
    expect(calls.find((call) => call.method === "POST")?.body).toEqual({
      question: "000034 有哪些本地事实？",
      date: "2026-04-02",
    });
    expect(await screen.findByText("个股只读事实")).toBeTruthy();
    expect(screen.getByText("个股 000034 profile")).toBeTruthy();
    expect(screen.getByText(/个股 000034 · as_of 2026-04-02 · 事实 1 条 · 缺失 2 区 · 仅原始行 1 区/)).toBeTruthy();
  });

  it("sends include_stock with up to three codes only for the external provider", async () => {
    const calls: { url: string; method: string; body?: unknown }[] = [];
    const llmStockResponse = {
      ...vetoResponse,
      question: "结合 000034 的本地事实回答",
      intent: "llm" as const,
      provider: "openai_compatible",
      answer: "外部模型仅引用本地个股事实。",
      citations: ["stock:000034:profile:latest", "sector:tdx:880472"],
      context: {
        news_items: 0,
        market_items: 0,
        sector_items: 1,
        stock_items: 1,
        stock_codes: ["000034"],
        stock_missing_sections: 2,
        stock_raw_only_sections: 1,
        chars: 180,
      },
      policy: { ...vetoResponse.policy, external_model: true, boundary: "只读外部模型问答" },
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
          return jsonResponse(llmStockResponse);
        }
        return jsonResponse({}, 404);
      }),
    );

    renderPanel("2026-04-02");
    const stockToggle = screen.getByLabelText("附本地个股事实") as HTMLInputElement;
    const sectorToggle = screen.getByLabelText("问答附本地板块事实") as HTMLInputElement;
    expect(stockToggle.disabled).toBe(true);
    expect(sectorToggle.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText(/问题（支持日期/), {
      target: { value: "结合 000034 的本地事实回答" },
    });
    fireEvent.click(screen.getByLabelText("使用外部模型"));
    expect(stockToggle.disabled).toBe(false);
    expect(sectorToggle.disabled).toBe(false);
    fireEvent.click(stockToggle);
    fireEvent.click(sectorToggle);
    fireEvent.change(screen.getByLabelText("问答个股代码（最多 3 个）"), {
      target: { value: "000034, 600519 invalid 000001 300750" },
    });
    fireEvent.click(screen.getByRole("button", { name: "提问" }));

    await waitFor(() => expect(calls.filter((call) => call.method === "POST")).toHaveLength(1));
    expect(calls.find((call) => call.method === "POST")?.body).toEqual({
      question: "结合 000034 的本地事实回答",
      date: "2026-04-02",
      provider: "openai_compatible",
      include_sectors: true,
      include_stock: true,
      stock_codes: ["000034", "600519", "000001"],
    });
    expect(await screen.findByText("外部模型问答")).toBeTruthy();
    expect(screen.getByText("板块 tdx:880472")).toBeTruthy();
    expect(
      screen.getByText(/上下文：新闻 0 \/ 市场 0 \/ 板块 1 条 \/ 个股 1 条 · 180 字符/),
    ).toBeTruthy();
    expect(screen.getByText(/代码 000034/)).toBeTruthy();
    expect(screen.getByText(/缺失 2 区/)).toBeTruthy();
    expect(screen.getByText(/仅原始行 1 区/)).toBeTruthy();
  });
});
