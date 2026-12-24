import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import {
  SectorSevenDayChart,
  type SectorChartFlowPoint,
  type SectorChartPoint,
} from "./sector-seven-day-chart";

const POINTS: SectorChartPoint[] = [
  { trade_date: "2026-12-17", value: 100, index_value: 1000, change_pct: 1, change_pct_unit: "unknown", turnover_amount: 100, amount_unit: "unknown", source: "f10" },
  { trade_date: "2026-12-18", value: 99.5, index_value: 1005, change_pct: -0.5, change_pct_unit: "unknown", turnover_amount: 200, amount_unit: "unknown", source: "f10" },
  { trade_date: "2026-12-19", value: null, index_value: null, change_pct: null, change_pct_unit: "unknown", turnover_amount: null, amount_unit: "unknown", source: "f10" },
  { trade_date: "2026-12-22", value: 102, index_value: 1020, change_pct: 2, change_pct_unit: "unknown", turnover_amount: 300, amount_unit: "unknown", source: "f10" },
  { trade_date: "2026-12-23", value: 101, index_value: 1025, change_pct: 0, change_pct_unit: "unknown", turnover_amount: 400, amount_unit: "unknown", source: "f10" },
  { trade_date: "2026-12-24", value: 100, index_value: 1030, change_pct: -1, change_pct_unit: "unknown", turnover_amount: 500, amount_unit: "unknown", source: "f10" },
  { trade_date: "2026-12-25", value: 103, index_value: 1040, change_pct: 1.5, change_pct_unit: "unknown", turnover_amount: 600, amount_unit: "unknown", source: "f10" },
];

const FLOWS: SectorChartFlowPoint[] = [
  { trade_date: "2026-12-17", source: "f10", main_net: 100, amount_unit: "unknown" },
  { trade_date: "2026-12-18", source: "f10", main_net: -50, amount_unit: "unknown" },
  { trade_date: "2026-12-19", source: "f10", main_net: null, amount_unit: "unknown" },
  { trade_date: "2026-12-22", source: "f10", main_net: 200, amount_unit: "unknown" },
  { trade_date: "2026-12-23", source: "f10", main_net: 0, amount_unit: "unknown" },
  { trade_date: "2026-12-24", source: "f10", main_net: -120, amount_unit: "unknown" },
  { trade_date: "2026-12-25", source: "f10", main_net: 30, amount_unit: "unknown" },
];

afterEach(() => {
  cleanup();
});

describe("SectorSevenDayChart", () => {
  it("renders composite view with summary, 7 points, broken line and bars", () => {
    render(
      <SectorSevenDayChart
        points={POINTS}
        flowPoints={FLOWS}
        metric="composite"
        title="证券七日走势"
      />,
    );

    const svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.getAttribute("role")).toBe("img");
    expect(svg.getAttribute("aria-label")).toContain("证券七日走势");
    expect(svg.getAttribute("aria-label")).toContain("6 个数据点");
    expect(svg.innerHTML).not.toContain("NaN");

    // 7 个交易日都有日期槽位；缺失的 12-19 把折线断成两段。
    const lines = svg.querySelectorAll('[data-testid^="sector-chart-line-"]');
    expect(lines.length).toBe(2);
    expect(svg.querySelectorAll('[data-testid^="sector-chart-bar-"]').length).toBe(5);
    expect(svg.querySelectorAll('[data-testid^="sector-chart-point-"]').length).toBe(6);

    // 摘要：累计涨跌 3.00（单位未确认，按原始值展示）、成交额 2100、主力净额 160、净流入 3/6、最大流入 +200、最大流出 -120。
    expect(screen.getByText("7 日累计涨跌")).toBeTruthy();
    expect(screen.getAllByText("+3.00").length).toBeGreaterThan(0);
    expect(screen.queryByText("+3.00%")).toBeNull();
    expect(svg.innerHTML).not.toContain("%");
    expect(screen.getByText("7 日成交额")).toBeTruthy();
    expect(screen.getByText("2,100")).toBeTruthy();
    expect(screen.getByText("7 日主力净额")).toBeTruthy();
    expect(screen.getByText("+160.00")).toBeTruthy();
    expect(screen.getByText("净流入天数")).toBeTruthy();
    expect(screen.getByText("3 / 6")).toBeTruthy();
    expect(screen.getByText("最大流入")).toBeTruthy();
    expect(screen.getByText("+200.00")).toBeTruthy();
    expect(screen.getByText("最大流出")).toBeTruthy();
    expect(screen.getByText("-120.00")).toBeTruthy();
  });

  it("shows hover tooltip with date and main net", () => {
    render(
      <SectorSevenDayChart points={POINTS} flowPoints={FLOWS} metric="composite" />,
    );
    expect(screen.queryByTestId("sector-chart-tooltip")).toBeNull();
    fireEvent.mouseEnter(screen.getByTestId("sector-chart-hit-0"));
    const tooltip = screen.getByTestId("sector-chart-tooltip");
    expect(tooltip.textContent).toContain("2026-12-17");
    expect(tooltip.textContent).toContain("累计涨跌");
    expect(tooltip.textContent).toContain("主力净额");
    fireEvent.mouseLeave(screen.getByTestId("sector-chart-hit-0"));
    expect(screen.queryByTestId("sector-chart-tooltip")).toBeNull();
  });

  it("switches metrics and toggles chart/table view", () => {
    render(<SectorSevenDayChart points={POINTS} flowPoints={FLOWS} metric="composite" />);
    fireEvent.click(screen.getByRole("button", { name: "主力净额" }));
    const svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.querySelectorAll('[data-testid^="sector-chart-bar-"]').length).toBe(5);
    expect(svg.querySelectorAll('[data-testid^="sector-chart-line-"]').length).toBe(0);

    fireEvent.click(screen.getByRole("button", { name: "数据表" }));
    expect(screen.queryByTestId("sector-seven-day-chart")).toBeNull();
    expect(screen.getByRole("columnheader", { name: "交易日" })).toBeTruthy();
    expect(screen.getByText("2026-12-19")).toBeTruthy();
    expect(screen.getByRole("columnheader", { name: "来源" })).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "图表" }));
    expect(screen.getByTestId("sector-seven-day-chart")).toBeTruthy();
  });

  it("draws a single point without NaN and reports one data point", () => {
    const single: SectorChartPoint[] = [
      { trade_date: "2026-12-24", value: 10, index_value: 10, source: "f10" },
    ];
    render(<SectorSevenDayChart points={single} metric="index_value" title="单点" />);
    const svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.getAttribute("aria-label")).toContain("1 个数据点");
    expect(svg.querySelectorAll('[data-testid^="sector-chart-point-"]').length).toBe(1);
    expect(svg.innerHTML).not.toContain("NaN");
  });

  it("handles all-equal negative values and keeps coordinates finite", () => {
    const flat: SectorChartPoint[] = [
      { trade_date: "2026-12-22", value: -5, index_value: -5, source: "f10" },
      { trade_date: "2026-12-23", value: -5, index_value: -5, source: "f10" },
      { trade_date: "2026-12-24", value: -5, index_value: -5, source: "f10" },
    ];
    render(<SectorSevenDayChart points={flat} metric="index_value" title="负值" />);
    const svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.innerHTML).not.toContain("NaN");
    const points = Array.from(svg.querySelectorAll('[data-testid^="sector-chart-point-"]'));
    expect(points.length).toBe(3);
    for (const point of points) {
      const cy = Number(point.getAttribute("cy"));
      expect(Number.isFinite(cy)).toBe(true);
    }
  });

  it("renders empty state without svg when all values are null", () => {
    const empty: SectorChartPoint[] = [
      { trade_date: "2026-12-22", value: null, index_value: null, change_pct: null, source: "f10" },
      { trade_date: "2026-12-23", value: null, index_value: null, change_pct: null, source: "f10" },
    ];
    render(<SectorSevenDayChart points={empty} metric="change_pct" unitNote="需先采集" />);
    expect(screen.queryByTestId("sector-seven-day-chart")).toBeNull();
    expect(screen.getByText("暂无 7 日序列")).toBeTruthy();
    expect(screen.getByText("需先采集")).toBeTruthy();
  });

  it("renders compact mode without toggles or summary", () => {
    render(
      <SectorSevenDayChart points={POINTS} metric="change_pct" compact />
    );
    expect(screen.getByTestId("sector-seven-day-chart")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "综合" })).toBeNull();
    expect(screen.queryByText("7 日累计涨跌")).toBeNull();
  });

  it("does not mix index_value into missing change or turnover metrics", () => {
    const mixed: SectorChartPoint[] = [
      {
        trade_date: "2026-12-22",
        value: 1370,
        index_value: 1370,
        change_pct: null,
        turnover_amount: null,
        source: "f10",
      },
      {
        trade_date: "2026-12-23",
        value: 1380,
        index_value: 1380,
        change_pct: 1.2,
        turnover_amount: 500,
        source: "f10",
      },
    ];
    render(<SectorSevenDayChart points={mixed} metric="change_pct" title="涨跌" />);
    let svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.getAttribute("aria-label")).toContain("1 个数据点");
    expect(svg.querySelectorAll('[data-testid^="sector-chart-point-"]').length).toBe(1);
    expect(svg.innerHTML).not.toContain("1370");
    cleanup();

    render(<SectorSevenDayChart points={mixed} metric="turnover_amount" title="成交额" />);
    svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.getAttribute("aria-label")).toContain("1 个数据点");
    expect(svg.querySelectorAll('[data-testid^="sector-chart-point-"]').length).toBe(1);
  });

  it("breaks the line when adjacent points change source", () => {
    const mixedSources: SectorChartPoint[] = [
      { trade_date: "2026-12-22", value: 10, index_value: 10, source: "f10" },
      { trade_date: "2026-12-23", value: 12, index_value: 12, source: "em" },
      { trade_date: "2026-12-24", value: 14, index_value: 14, source: "em" },
    ];
    render(<SectorSevenDayChart points={mixedSources} metric="index_value" title="来源" />);
    const svg = screen.getByTestId("sector-seven-day-chart");
    expect(svg.querySelectorAll('[data-testid^="sector-chart-line-"]').length).toBe(2);
    expect(svg.querySelector('[data-testid="sector-chart-line-0"]')).toBeTruthy();
    expect(svg.querySelector('[data-testid="sector-chart-line-1"]')).toBeTruthy();
  });
});
