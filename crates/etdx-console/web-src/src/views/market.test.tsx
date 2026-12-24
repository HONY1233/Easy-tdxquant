import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { MarketView } from "./market";

function jsonResponse(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

function renderMarket() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <MarketView />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  window.location.hash = "";
  vi.unstubAllGlobals();
});

describe("MarketView", () => {
  it("loads only the active tab and refreshes pools with the selected date", async () => {
    const urls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        urls.push(url);
        if (url.endsWith("/api/market/status")) {
          return jsonResponse({
            min_interval_ms: 1200,
            jitter_percent: 15,
            max_retries: 2,
            retry_base_delay_ms: 2000,
            cooldown_ms: 900000,
            completed_requests: 2,
            retries: 0,
            consecutive_failures: 0,
            cooldown_remaining_ms: 0,
            last_success_at: 1_700_000_000,
            last_error_at: null,
            last_error: null,
            cache_entries: 2,
            cache_hits: 1,
            cache_misses: 2,
            cache_coalesced: 0,
          });
        }
        if (url.endsWith("/api/market/emotion")) {
          return jsonResponse({
            source: "cls",
            market_degree: "59",
            shsz_balance: 123450000000,
            shsz_balance_change_px: 1200000000,
            preview_balance: null,
            preview_balance_change_px: null,
            up_ratio: "76.00%",
            up_ratio_num: 3520,
            up_open_num: 2100,
            performance: null,
            up_open_ratio: "45.20%",
            profit_ratio: "62.10%",
            up_down_dis: { rise_num: 3520, fall_num: 1832 },
            limit_up_board: [{ name: "一板", count: 50, continuous_rate: "20%" }],
          });
        }
        if (url.endsWith("/api/market/emotion-kph")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-22",
            realtime: true,
            zt: 112,
            dt: 2,
            sjzt: 95,
            sjdt: 2,
            stzt: 17,
            stdt: 0,
            rise_num: 3036,
            fall_num: 2008,
            sign: "题材炒作热度高",
            flat: 139,
            rise_dist: { "1": 500 },
            fall_dist: { "-1": 300 },
            szln: 12345,
            qscln: 45678,
            s_zrcs: 10000,
            q_zrcs: 20000,
          });
        }
        if (url.includes("/api/market/kph/sector-ranking")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-22",
            realtime: true,
            zs_type: "industry",
            items: [
              {
                plate_id: "BK001",
                plate_name: "半导体设备",
                amount: 1000000000,
                change_pct: 2.35,
                amplitude: 3.1,
                net_inflow: 120000000,
                net_inflow_5d: 300000000,
                buy_amount: 500000000,
                sell_amount: 380000000,
                turnover_rate: 4.2,
                market_cap: 90000000000,
                avg_change: 2.1,
                stock_count: 88,
                change_pct2: 2.3,
              },
            ],
            truncated: false,
          });
        }
        if (url.includes("/api/market/kph/sector-stocks")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-21",
            plate_id: "BK001",
            items: [
              {
                code: "688012",
                name: "中微公司",
                tags: "设备",
                price: 150.5,
                change_pct: 3.2,
                amount: 500000000,
                turnover_rate: 2.1,
                float_amount: 90000000000,
                main_buy: 200000000,
                main_sell: 100000000,
                main_net: 100000000,
                buy_ratio: 0.6,
                sell_ratio: 0.4,
                net_ratio: 0.2,
                limit_tag: null,
                rank_tag: null,
                recent_chg: 5,
                limit_count: 0,
                chg_1d: 3.2,
                chg_5d: 8.1,
                chg_20d: 12.5,
              },
            ],
            truncated: false,
          });
        }
        if (url.endsWith("/api/market/cls/wind")) {
          return jsonResponse({
            source: "cls",
            items: [{ plate_code: "cls001", plate_name: "算力", catalyst: "算力需求增长" }],
          });
        }
        if (url.includes("/api/market/cls/wind-stocks")) {
          return jsonResponse({
            source: "cls",
            plate_code: "cls001",
            items: [
              {
                secu_code: "sh600000",
                secu_name: "浦发银行",
                last_px: 10.5,
                change: 2.1,
                continuous: 1,
              },
            ],
          });
        }
        if (url.endsWith("/api/market/cls/mainline")) {
          return jsonResponse({ source: "cls", data: { fauect_1: "算力" } });
        }
        if (url.includes("/api/market/kph/limit-history")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-21",
            kind: "limit_up",
            items: [
              {
                code: "603929",
                name: "亚翔集成",
                limit_time: 34200,
                open_time: 0,
                seal_amount: 100000,
                limit_tag: "首板",
                limit_count: 1,
                themes: "芯片",
                net_inflow: 1000,
                turnover: 5000,
                turnover_rate: 4.5,
                market_cap: 8000000000,
                reason: "洁净室订单",
                seal_money: 200000,
                industry_id: "BK001",
                industry_zt: 3,
              },
            ],
            truncated: false,
          });
        }
        if (url.includes("/api/market/kph/limit-ladder")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-21",
            realtime: false,
            items: [
              {
                code: "603929",
                name: "亚翔集成",
                continuous: 2,
                limit_time_seconds: 34200,
                sector_code: "BK001",
                sector_name: "半导体",
                big_order_seal: 1,
                popularity: 1,
                sector_limit_up_count: 3,
                turnover: 5000,
                sector_turnover: 8000,
              },
            ],
          });
        }
        if (url.includes("/api/market/kph/market-review")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-21",
            realtime: false,
            st: 30,
            page: 1,
            items: [
              {
                time_min: "09:30",
                tag_id: "1",
                tag_name: "涨停",
                tag_shuxing: "题材",
                sector_code: "BK001",
                sector_name: "半导体",
                detail: "涨停潮",
                stocks: [{ code: "603929", name: "亚翔集成" }],
              },
            ],
          });
        }
        if (url.includes("/api/market/kph/limit-resumption")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-21",
            st: 100,
            page: 1,
            nums: { ZT: 50, DT: 2 },
            items: [
              {
                sector_code: "BK001",
                sector_name: "半导体",
                stocks: [
                  {
                    code: "603929",
                    name: "亚翔集成",
                    continuous_desc: "2连板",
                    continuous_count: 2,
                    concept: "芯片",
                    reason_tag: "洁净室",
                    reason_detail: "订单增长",
                  },
                ],
              },
            ],
          });
        }
        if (url.includes("/api/market/changes/detail")) {
          return jsonResponse({
            source: "eastmoney",
            date: "20261222",
            code: "603929",
            market: "1",
            items: [
              {
                time: "093015",
                type: "8201",
                type_name: "火箭发射",
                price: 11.5,
                change_pct: 10.05,
                volume: 1000,
              },
            ],
          });
        }
        if (url.includes("/api/market/changes")) {
          return jsonResponse({
            source: "eastmoney",
            change_type: "8201",
            change_type_name: "火箭发射",
            items: [
              {
                stock_code: "603929",
                stock_name: "亚翔集成",
                market: "1",
                time: "093015",
                change_pct: "10.05",
                change_type: "8201",
                change_type_name: "火箭发射",
              },
            ],
            truncated: false,
          });
        }
        if (url.includes("/api/market/em/index-quotes")) {
          return jsonResponse({
            source: "eastmoney",
            all: false,
            items: [
              {
                name: "上证指数",
                code: "000001",
                price: 3123.45,
                change_pct: 1.23,
                change_amt: 38.0,
                volume: 1000,
                amount: 200000,
                high: 3130,
                low: 3110,
                open: 3120,
                pre_close: 3119.65,
              },
            ],
          });
        }
        if (url.includes("/api/market/em/sector-stocks")) {
          return jsonResponse({
            source: "eastmoney",
            sector_code: "BK001",
            items: [{ stock_code: "688012", stock_name: "中微半导" }],
            truncated: false,
          });
        }
        if (url.includes("/api/market/em/sectors")) {
          return jsonResponse({
            source: "eastmoney",
            sector_type: "industry",
            items: [
              {
                sector_code: "BK001",
                sector_name: "半导体",
                price: 1234.5,
                change_pct: 2.35,
                change_amt: 28.1,
                volume: 1000,
                amount: 2000,
                amplitude: 3.1,
                turnover_rate: 4.2,
                total_market: 900000,
                main_inflow: 120000,
                lead_stock_name: "中微公司",
                lead_stock_code: "688012",
                lead_stock_chg: 3.2,
                up_count: 80,
                down_count: 8,
                top_drop_name: "某股",
                top_drop_code: "000001",
              },
            ],
            truncated: false,
          });
        }
        if (url.includes("/api/market/em/stock-belongs")) {
          return jsonResponse({
            source: "eastmoney",
            items: [{ stock_code: "600000", stock_name: "浦发银行", sector_name: "银行" }],
          });
        }
        if (url.includes("/api/market/cls/sector-industry")) {
          return jsonResponse({
            source: "cls",
            items: [
              {
                secu_name: "半导体",
                secu_code: "cls80195",
                change: 2.3,
                main_fund_diff: 1000,
                limit_up: 5,
                limit_down: 0,
                limit_up_num: 10,
                limit_down_num: 0,
                trade_status: "open",
                first_stock: { secu_name: "中微公司", secu_code: "sh688012", change: 3.2 },
              },
            ],
          });
        }
        if (url.includes("/api/market/cls/stock-kline")) {
          return jsonResponse({
            source: "cls",
            stock_code: "sh600000",
            kline_type: "daily",
            limit: 50,
            offset: 0,
            items: [
              {
                date: "2026-05-14",
                open: 10.0,
                close: 10.5,
                high: 10.8,
                low: 9.9,
                volume: 1000,
                amount: 2000,
                change: 0.5,
                change_rate: 5.0,
              },
            ],
          });
        }
        if (url.includes("/api/market/cls/stock-timeline")) {
          return jsonResponse({
            source: "cls",
            stock_code: "sh600000",
            items: [
              {
                date: "2026-05-14",
                minute: "09:30",
                last_px: 10.5,
                business_balance: 100,
                business_amount: 10,
                open_px: 10.0,
                preclose_px: 9.9,
                av_px: 10.2,
              },
            ],
          });
        }
        if (url.includes("/api/market/wencai")) {
          return jsonResponse({
            source: "wencai",
            query: "市盈率小于20",
            page: 1,
            perpage: 50,
            title: ["股票代码", "股票简称"],
            items: [["600000", "浦发银行"]],
          });
        }
        if (url.endsWith("/api/market/zt-reasons")) {
          return jsonResponse({
            source: "cls",
            items: [
              {
                secu_code: "sh603929",
                secu_name: "亚翔集成",
                last_px: 11.5,
                change: 10.05,
                up_reason: "芯片洁净室",
              },
            ],
          });
        }
        if (url.endsWith("/api/market/sector-heat")) {
          return jsonResponse({
            source: "cls",
            items: [
              {
                plate_code: "cls80195",
                plate_name: "半导体芯片",
                rank: 1,
                cur_heat: 99.5,
                rank_change: 3,
                is_new: 1,
              },
            ],
          });
        }
        if (url.endsWith("/api/market/sector-rotation?days=4")) {
          return jsonResponse({
            source: "cls",
            days: 4,
            items: [
              {
                trade_date: "2026-12-19",
                plates: [{ plate_code: "cls80195", plate_name: "半导体芯片", change: 2.35 }],
              },
            ],
          });
        }
        if (url.includes("/api/market/limit-up")) {
          return jsonResponse({
            source: "eastmoney",
            date: "20261219",
            items: [
              {
                date: "20261219",
                stock_code: "603929",
                stock_name: "亚翔集成",
                market: "1",
                price: 11.5,
                change_pct: 10.05,
                amount: 36950208,
                circ_market: 5000000000,
                circ_share: 430000000,
                turnover_rate: 5.2,
                continuous: 2,
                first_zt_time: "093015",
                last_zt_time: "145209",
                main_inflow: 1000000,
                open_times: 1,
                sector: "半导体",
                zt_days: 1,
                zt_count: 2,
              },
            ],
          });
        }
        if (url.includes("/api/market/hot-rank")) {
          return jsonResponse({
            source: "ths",
            quote_enriched: false,
            items: [
              {
                rank: 1,
                code: "000001",
                name: "平安银行",
                price: null,
                change_pct: null,
                change_amt: null,
                tag: { market_topic: "银行" },
              },
            ],
          });
        }
        return jsonResponse({});
      }),
    );

    renderMarket();

    expect(await screen.findByRole("heading", { name: "市场雷达" })).toBeTruthy();
    expect(await screen.findByText("76.00%")).toBeTruthy();
    expect(await screen.findByText("题材炒作热度高")).toBeTruthy();
    expect(await screen.findByText("芯片洁净室")).toBeTruthy();
    expect(await screen.findByText("成功 2 次")).toBeTruthy();
    expect(screen.getByText(/缓存 2 条 · 命中 1 · 未命中 2 · 合并 0/)).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/sector-heat"))).toBe(false);
    expect(urls.some((url) => url.includes("/api/market/kph/limit-history"))).toBe(false);
    expect(urls.some((url) => url.includes("/api/market/changes"))).toBe(false);
    expect(urls.some((url) => url.includes("/api/market/em/index-quotes"))).toBe(false);
    expect(urls.some((url) => url.includes("/api/market/wencai"))).toBe(false);

    fireEvent.click(screen.getByRole("tab", { name: "板块热度" }));
    expect((await screen.findAllByText("半导体芯片")).length).toBeGreaterThan(0);
    expect(await screen.findByText("半导体设备")).toBeTruthy();
    expect(await screen.findByText("算力需求增长")).toBeTruthy();
    expect(await screen.findByText("算力")).toBeTruthy();
    expect(urls.some((url) => url.endsWith("/api/market/sector-heat"))).toBe(true);
    expect(urls.some((url) => url.includes("/api/market/kph/sector-ranking"))).toBe(true);

    fireEvent.click(await screen.findByRole("button", { name: "查看成分" }));
    expect(await screen.findByText("中微公司")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/kph/sector-stocks"))).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: "历史复盘" }));
    expect(await screen.findByText("洁净室订单")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/kph/limit-history"))).toBe(true);
    expect(urls.some((url) => url.includes("/api/market/kph/limit-ladder"))).toBe(false);

    fireEvent.change(screen.getByLabelText("历史复盘视图"), {
      target: { value: "ladder" },
    });
    expect(await screen.findByText("半导体")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/kph/limit-ladder"))).toBe(true);

    fireEvent.change(screen.getByLabelText("历史复盘视图"), {
      target: { value: "review" },
    });
    expect(await screen.findByText("涨停潮")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/kph/market-review"))).toBe(true);

    fireEvent.change(screen.getByLabelText("历史复盘视图"), {
      target: { value: "resumption" },
    });
    expect(await screen.findByText("订单增长")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/kph/limit-resumption"))).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: "盘口异动" }));
    expect(await screen.findByText("火箭发射")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/changes?"))).toBe(true);
    fireEvent.click(await screen.findByRole("button", { name: "查看" }));
    expect(await screen.findByText(/异动详情/)).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/changes/detail"))).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: "人气榜" }));
    expect(await screen.findByText("平安银行")).toBeTruthy();
    expect(screen.getByText("银行")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "指数板块" }));
    expect(await screen.findByText("上证指数")).toBeTruthy();
    expect((await screen.findAllByText("半导体")).length).toBeGreaterThan(0);
    expect(await screen.findByText("cls80195")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/em/index-quotes"))).toBe(true);
    expect(urls.some((url) => url.includes("/api/market/em/sectors"))).toBe(true);
    expect(urls.some((url) => url.includes("/api/market/cls/sector-industry"))).toBe(true);

    fireEvent.click(await screen.findByRole("button", { name: "查看成分" }));
    expect(await screen.findByText("中微半导")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/em/sector-stocks"))).toBe(true);

    fireEvent.change(screen.getByLabelText("个股代码列表"), {
      target: { value: "600000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "查询所属板块" }));
    expect(await screen.findByText("银行")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/em/stock-belongs"))).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: "个股工具" }));
    fireEvent.change(screen.getByLabelText("个股代码"), {
      target: { value: "600000" },
    });
    fireEvent.click(screen.getByRole("button", { name: "查询个股" }));
    expect((await screen.findAllByText("2026-05-14")).length).toBeGreaterThan(0);
    expect(urls.some((url) => url.includes("/api/market/cls/stock-kline"))).toBe(true);
    expect(urls.some((url) => url.includes("/api/market/cls/stock-timeline"))).toBe(true);

    fireEvent.change(screen.getByLabelText("问财查询"), {
      target: { value: "市盈率小于20" },
    });
    fireEvent.click(screen.getByRole("button", { name: "查询问财" }));
    expect(await screen.findByText("浦发银行")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/wencai"))).toBe(true);

    fireEvent.click(screen.getByRole("tab", { name: "涨停池" }));
    expect(await screen.findByText("亚翔集成")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("涨停池交易日期"), {
      target: { value: "2026-12-19" },
    });
    await waitFor(() =>
      expect(
        urls.some((url) => url.endsWith("/api/market/limit-up?date=2026-12-19")),
      ).toBe(true),
    );
  });

  it("reads ?tab= from the hash, keeps the hash in sync and falls back for unknown tabs", async () => {
    const urls: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        urls.push(url);
        if (url.endsWith("/api/market/status")) {
          return jsonResponse({
            min_interval_ms: 1200,
            jitter_percent: 15,
            max_retries: 2,
            retry_base_delay_ms: 2000,
            cooldown_ms: 900000,
            completed_requests: 0,
            retries: 0,
            consecutive_failures: 0,
            cooldown_remaining_ms: 0,
            last_success_at: null,
            last_error_at: null,
            last_error: null,
            cache_entries: 0,
            cache_hits: 0,
            cache_misses: 0,
            cache_coalesced: 0,
          });
        }
        if (url.includes("/api/market/em/index-quotes")) {
          return jsonResponse({ source: "eastmoney", all: false, items: [] });
        }
        if (url.includes("/api/market/em/sectors")) {
          return jsonResponse({
            source: "eastmoney",
            sector_type: "industry",
            items: [],
            truncated: false,
          });
        }
        if (url.includes("/api/market/cls/sector-industry")) {
          return jsonResponse({ source: "cls", items: [] });
        }
        if (url.endsWith("/api/market/sector-heat")) {
          return jsonResponse({ source: "cls", items: [] });
        }
        if (url.endsWith("/api/market/sector-rotation?days=4")) {
          return jsonResponse({ source: "cls", days: 4, items: [] });
        }
        if (url.endsWith("/api/market/zt-reasons")) {
          return jsonResponse({ source: "cls", items: [] });
        }
        if (url.includes("/api/market/kph/sector-ranking")) {
          return jsonResponse({
            source: "kaipanhong",
            date: "2026-12-22",
            realtime: true,
            zs_type: "industry",
            items: [],
            truncated: false,
          });
        }
        if (url.endsWith("/api/market/cls/wind")) {
          return jsonResponse({ source: "cls", items: [] });
        }
        if (url.endsWith("/api/market/cls/mainline")) {
          return jsonResponse({ source: "cls", data: {} });
        }
        if (url.endsWith("/api/market/emotion")) {
          return jsonResponse({
            source: "cls",
            market_degree: "50",
            shsz_balance: 0,
            shsz_balance_change_px: 0,
            preview_balance: null,
            preview_balance_change_px: null,
            up_ratio: "50.00%",
            up_ratio_num: 0,
            up_open_num: 0,
            performance: null,
            up_open_ratio: "0%",
            profit_ratio: "0%",
            up_down_dis: { rise_num: 0, fall_num: 0 },
            limit_up_board: [],
          });
        }
        return jsonResponse({});
      }),
    );

    window.location.hash = "#/market?tab=indices";
    renderMarket();
    expect(
      (await screen.findByRole("tab", { name: "指数板块" })).getAttribute("aria-selected"),
    ).toBe("true");
    await waitFor(() =>
      expect(urls.some((url) => url.includes("/api/market/em/index-quotes"))).toBe(true),
    );
    expect(urls.some((url) => url.endsWith("/api/market/emotion"))).toBe(false);

    fireEvent.click(screen.getByRole("tab", { name: "板块热度" }));
    expect(window.location.hash).toBe("#/market?tab=sectors");
    await waitFor(() =>
      expect(urls.some((url) => url.endsWith("/api/market/sector-heat"))).toBe(true),
    );

    cleanup();
    window.location.hash = "#/market?tab=not-a-tab";
    urls.length = 0;
    renderMarket();
    expect(
      (await screen.findByRole("tab", { name: "市场情绪" })).getAttribute("aria-selected"),
    ).toBe("true");
    expect(await screen.findByText("50.00%")).toBeTruthy();
    expect(urls.some((url) => url.includes("/api/market/em/index-quotes"))).toBe(false);
  });
});
