import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { CninfoView } from "./cninfo";

const STATUS = {
  min_interval_ms: 5000,
  jitter_percent: 20,
  max_retries: 1,
  retry_base_delay_ms: 5000,
  cooldown_ms: 1800000,
  completed_requests: 2,
  retries: 0,
  consecutive_failures: 0,
  cooldown_remaining_ms: 0,
  last_success_at: 1,
  last_error_at: null,
  last_error: null,
  pdf_timeout_ms: 30000,
  daily_request_budget: 200,
  max_pages_per_query: 5,
  cache_entries: 0,
  cache_bytes: 0,
  company_count: 1,
  announcement_count: 1,
  irm_question_count: 1,
  profile_count: 1,
  datacenter_record_count: 1,
};

const COMPANY = {
  code: "000001",
  name: "平安银行",
  pinyin: "payh",
  category: "A股",
  org_id: "gssz0000001",
  exchange: "szse",
  delisted: false,
};

const ANNOUNCEMENT = {
  announcement_id: "1225724977",
  code: "000001",
  sec_name: "平安银行",
  org_id: "gssz0000001",
  title: "平安银行投资者关系活动记录表",
  published_at: "2026-12-15 00:00:00",
  timestamp_ms: 1797264000000,
  category: "定期报告",
  column_id: null,
  page_column: null,
  announcement_type: null,
  pdf_url: "https://static.cninfo.com.cn/finalpage/2026-12-15/1225724977.PDF",
  detail_url: "https://www.cninfo.com.cn/new/disclosure/detail?announcementId=1225724977",
  adjunct_size: 216,
  adjunct_type: "PDF",
  content_hash: null,
  first_seen_at: "2026-12-23T00:00:00Z",
  last_seen_at: "2026-12-23T00:00:00Z",
  run_id: null,
};

const IRM = {
  question_id: "q1",
  code: "000001",
  sec_name: "平安银行",
  question: "分红计划如何？",
  answer: "请关注公告。",
  answered: true,
  asked_at: "2026-12-20 10:00:00",
  answered_at: "2026-12-21 09:00:00",
  asked_ms: 1797264000000,
  answered_ms: 1797320000000,
  source_url: "https://irm.cninfo.com.cn/ircs/question/questionDetail?questionId=q1",
  first_seen_at: "2026-12-23T00:00:00Z",
  last_seen_at: "2026-12-23T00:00:00Z",
  run_id: null,
};

const PROFILE = {
  code: "000001",
  name: "平安银行",
  short_name: "平安银行",
  full_name: "平安银行股份有限公司",
  org_id: "gssz0000001",
  stock_type: "S",
  industry: "货币金融服务",
  market: "深交所主板",
  website: "https://bank.example",
  email: "ir@example.com",
  phone: "0755-1",
  address: "深圳",
  office_address: "深圳福田",
  business_scope: "吸收公众存款",
  company_intro: "公司简介",
  main_business: "银行业务",
  registered_capital: "1940591.8",
  founded_at: "1987-12-22",
  listed_at: "1991-04-03",
  legal_representative: "周强",
  chairman: "谢永林",
  controller: "中国平安",
  concepts: "沪深300",
  region: "",
};

function responseFor(url: string): unknown {
  if (url.includes("/api/cninfo/status")) return STATUS;
  if (url.includes("/api/cninfo/companies")) return { source: "cache", items: [COMPANY] };
  if (url.includes("/api/cninfo/announcements")) {
    return {
      source: "cache",
      code: "000001",
      company: COMPANY,
      items: [ANNOUNCEMENT],
      total: 1,
      page: 1,
      page_size: 20,
      has_more: false,
    };
  }
  if (url.includes("/api/cninfo/irm/questions")) {
    return {
      source: "cache",
      code: "000001",
      company: COMPANY,
      items: [IRM],
      total: 1,
      page: 1,
      page_size: 20,
      has_more: false,
    };
  }
  if (url.includes("/api/cninfo/profile")) {
    return { source: "cache", code: "000001", company: COMPANY, profile: PROFILE };
  }
  if (url.includes("/api/cninfo/datacenter")) {
    return {
      source: "cache",
      code: "000001",
      dataset: "main_indicators",
      label: "主要指标",
      items: [
        {
          record_key: "main_indicators:0",
          period: "2025-12-31",
          payload: { enddate: "2025-12-31", f004N: 2.07 },
          updated_at: "2026-12-23T00:00:00Z",
        },
      ],
      sync: { code: "000001", dataset: "main_indicators", fetched_at: "2026-12-23T00:00:00Z", record_count: 1 },
    };
  }
  return {};
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  window.location.hash = "";
});

describe("CninfoView", () => {
  it("switches between announcements, IRM, profile and data center", async () => {
    window.location.hash = "#/cninfo?code=000001";
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        return new Response(JSON.stringify(responseFor(url)), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }),
    );
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={client}>
        <CninfoView />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("平安银行投资者关系活动记录表")).toBeTruthy();
    expect(screen.getByRole("tab", { name: "公告" }).getAttribute("aria-selected")).toBe("true");

    fireEvent.click(screen.getByRole("tab", { name: "互动易" }));
    expect(await screen.findByText("分红计划如何？")).toBeTruthy();
    expect(screen.getAllByText("已回复").length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole("tab", { name: "公司资料" }));
    expect(await screen.findByText("平安银行股份有限公司")).toBeTruthy();
    expect(screen.getByText("货币金融服务")).toBeTruthy();

    fireEvent.click(screen.getByRole("tab", { name: "数据中心" }));
    expect((await screen.findAllByText("2025-12-31")).length).toBeGreaterThan(0);
    expect(screen.getByText("2.07")).toBeTruthy();
  });
});
