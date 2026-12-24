// 市场雷达：指数板块与个股工具面板。
import { useState } from "react";
import { Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { cn } from "@/components/ui/utils";
import {
  useMarketClsSectorIndustry,
  useMarketClsStockKline,
  useMarketClsStockTimeline,
  useMarketEmIndexQuotes,
  useMarketEmSectorStocks,
  useMarketEmSectors,
  useMarketEmStockBelongs,
  useMarketWencai,
} from "@/api/market";
import {
  amount,
  changeTone,
  fixed2,
  percent,
  plainValue,
  scalarText,
} from "./market-shared";

function wencaiTitleText(value: unknown): string {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return Object.entries(value as Record<string, unknown>)
      .map(([key, dates]) => {
        const label = key.replace(/[\r\n]+/g, " ").trim();
        if (Array.isArray(dates) && dates.length > 0) {
          return `${label}(${dates.map((date) => plainValue(date)).join("/")})`;
        }
        return label;
      })
      .join(" ");
  }
  return plainValue(value).replace(/<br\s*\/?>/gi, " ");
}

function firstStockText(value: Record<string, unknown>): string {
  const parts = [plainValue(value.secu_name), plainValue(value.secu_code), plainValue(value.change)]
    .filter((part) => part !== "—");
  return parts.length > 0 ? parts.join(" · ") : "—";
}

export function IndicesSectorTab() {
  const [showAll, setShowAll] = useState(false);
  const indices = useMarketEmIndexQuotes(showAll);
  const [sectorType, setSectorType] = useState("industry");
  const sectors = useMarketEmSectors(sectorType);
  const [selected, setSelected] = useState<{ code: string; name: string } | null>(null);
  const sectorStocks = useMarketEmSectorStocks(selected?.code ?? "", Boolean(selected));
  const clsIndustry = useMarketClsSectorIndustry();
  const [codesDraft, setCodesDraft] = useState("");
  const [codesQuery, setCodesQuery] = useState("");
  const belongs = useMarketEmStockBelongs(codesQuery, Boolean(codesQuery));

  return (
    <div className="space-y-4">
      <Panel
        title="东方财富指数行情"
        hint={indices.data ? `来源：${indices.data.source} · ${indices.data.all ? "全部指数" : "默认六大指数"}` : "东方财富 push2delay"}
        actions={
          <Select
            aria-label="指数范围"
            value={showAll ? "all" : "default"}
            className="h-7 text-[12px]"
            onChange={(event) => setShowAll(event.target.value === "all")}
          >
            <option value="default">默认六大指数</option>
            <option value="all">全部指数</option>
          </Select>
        }
      >
        <ErrorLine error={indices.isError ? indices.error : null} />
        {indices.isLoading && <Skeleton className="h-20 w-full" />}
        {indices.data && (indices.data.items ?? []).length === 0 && (
          <EmptyState title="暂无指数行情" />
        )}
        {indices.data && (indices.data.items ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[900px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">名称</th>
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">最新</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌额</th>
                  <th className="py-1.5 pr-3 font-normal">最高</th>
                  <th className="py-1.5 pr-3 font-normal">最低</th>
                  <th className="py-1.5 pr-3 font-normal">开盘</th>
                  <th className="py-1.5 pr-3 font-normal">昨收</th>
                  <th className="py-1.5 pr-3 font-normal">成交量</th>
                  <th className="py-1.5 font-normal">成交额</th>
                </tr>
              </thead>
              <tbody>
                {(indices.data.items ?? []).map((item) => (
                  <tr key={item.code} className="border-b border-line-soft/60 last:border-b-0">
                    <td className="py-1.5 pr-3 text-fg">{item.name}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{item.code}</td>
                    <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                      {percent(item.change_pct)}
                    </td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_amt))}>
                      {fixed2(item.change_amt)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.high)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.low)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.open)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.pre_close)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.volume)}</td>
                    <td className="py-1.5 font-mono text-muted">{amount(item.amount)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title="东方财富板块排行"
        hint={sectors.data ? `来源：${sectors.data.source} · 点击查看成分股` : "东方财富"}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <Select
              aria-label="东财板块类型"
              value={sectorType}
              className="h-7 text-[12px]"
              onChange={(event) => {
                setSectorType(event.target.value);
                setSelected(null);
              }}
            >
              <option value="industry">行业</option>
              <option value="concept">概念</option>
              <option value="industry_l1">一级行业</option>
              <option value="industry_l2">二级行业</option>
              <option value="industry_l3">三级行业</option>
            </Select>
            <a
              href={
                selected
                  ? `#/sectors?q=${encodeURIComponent(selected.name)}`
                  : "#/sectors"
              }
              className="text-[11px] text-primary hover:underline"
            >
              在板块中心查看
            </a>
          </div>
        }
      >
        <ErrorLine error={sectors.isError ? sectors.error : null} />
        {sectors.isLoading && <Skeleton className="h-20 w-full" />}
        {sectors.data && (sectors.data.items ?? []).length === 0 && (
          <EmptyState title="暂无东财板块排行" />
        )}
        {sectors.data && (sectors.data.items ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[1040px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">板块</th>
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌额</th>
                  <th className="py-1.5 pr-3 font-normal">振幅</th>
                  <th className="py-1.5 pr-3 font-normal">换手</th>
                  <th className="py-1.5 pr-3 font-normal">主力净流入</th>
                  <th className="py-1.5 pr-3 font-normal">领涨股</th>
                  <th className="py-1.5 pr-3 font-normal">涨/跌家数</th>
                  <th className="py-1.5 font-normal">成分</th>
                </tr>
              </thead>
              <tbody>
                {(sectors.data.items ?? []).map((item, index) => (
                  <tr
                    key={`${item.sector_code}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 text-fg">{item.sector_name}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{item.sector_code}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                      {percent(item.change_pct)}
                    </td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_amt))}>
                      {fixed2(item.change_amt)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{percent(item.amplitude)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{percent(item.turnover_rate)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.main_inflow)}</td>
                    <td className="py-1.5 pr-3 text-muted">
                      {item.lead_stock_name} {item.lead_stock_code}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {scalarText(item.up_count)} / {scalarText(item.down_count)}
                    </td>
                    <td className="py-1.5">
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() =>
                          setSelected({ code: item.sector_code, name: item.sector_name })
                        }
                      >
                        查看成分
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {sectors.data?.truncated && (
          <p className="mt-2 text-[11px] text-faint">结果已按分页上限截断。</p>
        )}
      </Panel>

      {selected && (
        <Panel
          title={`${selected.name} · 成分股`}
          hint={sectorStocks.data ? `来源：${sectorStocks.data.source} · ${selected.code}` : selected.code}
          actions={
            <a
              href={`#/sectors?q=${encodeURIComponent(selected.name)}`}
              className="text-[11px] text-primary hover:underline"
            >
              在板块中心查看
            </a>
          }
        >
          <ErrorLine error={sectorStocks.isError ? sectorStocks.error : null} />
          {sectorStocks.isLoading && <Skeleton className="h-20 w-full" />}
          {sectorStocks.data && (sectorStocks.data.items ?? []).length === 0 && (
            <EmptyState title="暂无成分股" />
          )}
          {sectorStocks.data && (sectorStocks.data.items ?? []).length > 0 && (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[420px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">代码</th>
                    <th className="py-1.5 font-normal">名称</th>
                  </tr>
                </thead>
                <tbody>
                  {(sectorStocks.data.items ?? []).map((item, index) => (
                    <tr
                      key={`${item.stock_code}-${index}`}
                      className="border-b border-line-soft/60 last:border-b-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-muted">{item.stock_code}</td>
                      <td className="py-1.5 text-fg">{item.stock_name}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {sectorStocks.data?.truncated && (
            <p className="mt-2 text-[11px] text-faint">结果已按分页上限截断。</p>
          )}
        </Panel>
      )}

      <Panel
        title="个股所属板块"
        hint="输入 6/0/3/920 开头代码，逗号或空格分隔；最多 50 个"
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              aria-label="个股代码列表"
              placeholder="600000,000001"
              value={codesDraft}
              className="h-7 w-[180px] font-mono text-[12px]"
              onChange={(event) => setCodesDraft(event.target.value)}
            />
            <Button
              size="sm"
              variant="outline"
              onClick={() => setCodesQuery(codesDraft.trim())}
              disabled={!codesDraft.trim()}
            >
              查询所属板块
            </Button>
          </div>
        }
      >
        <ErrorLine error={belongs.isError ? belongs.error : null} />
        {belongs.isLoading && <Skeleton className="h-16 w-full" />}
        {belongs.data && (belongs.data.items ?? []).length === 0 && (
          <EmptyState title="暂无所属板块数据" />
        )}
        {belongs.data && (belongs.data.items ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[420px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">名称</th>
                  <th className="py-1.5 font-normal">所属板块</th>
                </tr>
              </thead>
              <tbody>
                {(belongs.data.items ?? []).map((item, index) => (
                  <tr
                    key={`${item.stock_code}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">{item.stock_code}</td>
                    <td className="py-1.5 pr-3 text-fg">{item.stock_name}</td>
                    <td className="py-1.5 text-muted">
                      <a
                        href={`#/sectors?q=${encodeURIComponent(item.sector_name)}`}
                        className="text-primary hover:underline"
                      >
                        {item.sector_name}
                      </a>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title="财联社行业板块"
        hint={clsIndustry.data ? `来源：${clsIndustry.data.source}` : "财联社 x-quote"}
      >
        <ErrorLine error={clsIndustry.isError ? clsIndustry.error : null} />
        {clsIndustry.isLoading && <Skeleton className="h-20 w-full" />}
        {clsIndustry.data && (clsIndustry.data.items ?? []).length === 0 && (
          <EmptyState title="暂无财联社行业板块" />
        )}
        {clsIndustry.data && (clsIndustry.data.items ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[980px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">板块</th>
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">主力净流入</th>
                  <th className="py-1.5 pr-3 font-normal">涨停</th>
                  <th className="py-1.5 pr-3 font-normal">跌停</th>
                  <th className="py-1.5 pr-3 font-normal">涨停数</th>
                  <th className="py-1.5 pr-3 font-normal">跌停数</th>
                  <th className="py-1.5 pr-3 font-normal">状态</th>
                  <th className="py-1.5 font-normal">领涨股</th>
                </tr>
              </thead>
              <tbody>
                {(clsIndustry.data.items ?? []).map((item, index) => (
                  <tr
                    key={`${scalarText(item.secu_code)}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 text-fg">
                      <a
                        href={`#/sectors?q=${encodeURIComponent(scalarText(item.secu_name))}`}
                        className="text-primary hover:underline"
                      >
                        {scalarText(item.secu_name)}
                      </a>
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.secu_code)}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change))}>
                      {percent(item.change)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.main_fund_diff)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.limit_up)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.limit_down)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.limit_up_num)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.limit_down_num)}</td>
                    <td className="py-1.5 pr-3 text-muted">{scalarText(item.trade_status)}</td>
                    <td className="py-1.5 text-muted">{firstStockText(item.first_stock ?? {})}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </div>
  );
}

export function StockToolTab() {
  const [codeDraft, setCodeDraft] = useState("");
  const [codeQuery, setCodeQuery] = useState("");
  const [klineType, setKlineType] = useState("daily");
  const [limit, setLimit] = useState(50);
  const [offset, setOffset] = useState(0);
  const kline = useMarketClsStockKline(codeQuery, klineType, limit, offset, Boolean(codeQuery));
  const timeline = useMarketClsStockTimeline(codeQuery, Boolean(codeQuery));

  const [wencaiDraft, setWencaiDraft] = useState("");
  const [wencaiQuery, setWencaiQuery] = useState("");
  const [page, setPage] = useState(1);
  const [perpage, setPerpage] = useState(50);
  const wencai = useMarketWencai(wencaiQuery, page, perpage, Boolean(wencaiQuery));
  const wencaiTitle = (wencai.data?.title ?? []).map((value) => wencaiTitleText(value));
  const wencaiRows = wencai.data?.items ?? [];
  const firstRow = wencaiRows[0];
  const wencaiColumns =
    wencaiTitle.length > 0
      ? wencaiTitle
      : firstRow && typeof firstRow === "object" && !Array.isArray(firstRow)
        ? Object.keys(firstRow as Record<string, unknown>)
        : [];

  return (
    <div className="space-y-4">
      <Panel
        title="财联社个股 K 线与分时"
        hint="手动输入代码后查询；共用市场雷达限流器"
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              aria-label="个股代码"
              placeholder="600000"
              value={codeDraft}
              className="h-7 w-[110px] font-mono text-[12px]"
              onChange={(event) => setCodeDraft(event.target.value)}
            />
            <Button
              size="sm"
              variant="outline"
              onClick={() => setCodeQuery(codeDraft.trim())}
              disabled={!codeDraft.trim()}
            >
              查询个股
            </Button>
            <Select
              aria-label="K线周期"
              value={klineType}
              className="h-7 text-[12px]"
              onChange={(event) => setKlineType(event.target.value)}
            >
              <option value="daily">日线</option>
              <option value="weekly">周线</option>
              <option value="monthly">月线</option>
              <option value="yearly">年线</option>
            </Select>
            <Select
              aria-label="K线条数"
              value={String(limit)}
              className="h-7 text-[12px]"
              onChange={(event) => setLimit(Number(event.target.value))}
            >
              {[20, 50, 100, 200].map((value) => (
                <option key={value} value={value}>
                  {value} 条
                </option>
              ))}
            </Select>
            <Input
              type="number"
              aria-label="K线偏移"
              value={offset}
              min={0}
              className="h-7 w-[78px] font-mono text-[12px]"
              onChange={(event) => setOffset(Math.max(0, Number(event.target.value) || 0))}
            />
          </div>
        }
      >
        <ErrorLine error={kline.isError ? kline.error : null} />
        {kline.isLoading && <Skeleton className="h-20 w-full" />}
        {kline.data && (kline.data.items ?? []).length === 0 && (
          <EmptyState title="暂无 K 线数据" hint="请输入 6/0/3/920 开头代码后查询。" />
        )}
        {kline.data && (kline.data.items ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[820px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">日期</th>
                  <th className="py-1.5 pr-3 font-normal">开盘</th>
                  <th className="py-1.5 pr-3 font-normal">收盘</th>
                  <th className="py-1.5 pr-3 font-normal">最高</th>
                  <th className="py-1.5 pr-3 font-normal">最低</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌额</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">成交量</th>
                  <th className="py-1.5 font-normal">成交额</th>
                </tr>
              </thead>
              <tbody>
                {(kline.data.items ?? []).map((item, index) => (
                  <tr
                    key={`${scalarText(item.date)}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.date)}</td>
                    <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.open)}</td>
                    <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.close)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.high)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.low)}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change))}>
                      {fixed2(item.change)}
                    </td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_rate))}>
                      {percent(item.change_rate)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.volume)}</td>
                    <td className="py-1.5 font-mono text-muted">{amount(item.amount)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title="财联社个股分时"
        hint={timeline.data ? `来源：${timeline.data.source} · ${timeline.data.stock_code}` : "手动查询"}
      >
        <ErrorLine error={timeline.isError ? timeline.error : null} />
        {timeline.isLoading && <Skeleton className="h-20 w-full" />}
        {timeline.data && (timeline.data.items ?? []).length === 0 && (
          <EmptyState title="暂无分时数据" />
        )}
        {timeline.data && (timeline.data.items ?? []).length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[860px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">日期</th>
                  <th className="py-1.5 pr-3 font-normal">时间</th>
                  <th className="py-1.5 pr-3 font-normal">最新价</th>
                  <th className="py-1.5 pr-3 font-normal">均价</th>
                  <th className="py-1.5 pr-3 font-normal">开盘</th>
                  <th className="py-1.5 pr-3 font-normal">昨收</th>
                  <th className="py-1.5 pr-3 font-normal">成交量</th>
                  <th className="py-1.5 font-normal">成交额</th>
                </tr>
              </thead>
              <tbody>
                {(timeline.data.items ?? []).map((item, index) => (
                  <tr
                    key={`${scalarText(item.date)}-${scalarText(item.minute)}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.date)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.minute)}</td>
                    <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.last_px)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.av_px)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.open_px)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{fixed2(item.preclose_px)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.business_amount)}</td>
                    <td className="py-1.5 font-mono text-muted">{amount(item.business_balance)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title="问财自然语言选股"
        hint="依赖第三方 Cookie 服务，仅手动触发；每次查询会按共享限流器串行请求 Cookie 与问财页面"
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              aria-label="问财查询"
              placeholder="市盈率小于20 且 净利润增长"
              value={wencaiDraft}
              className="h-7 w-[240px] text-[12px]"
              onChange={(event) => setWencaiDraft(event.target.value)}
            />
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                setWencaiQuery(wencaiDraft.trim());
                setPage(1);
              }}
              disabled={!wencaiDraft.trim()}
            >
              查询问财
            </Button>
            <Select
              aria-label="问财页码"
              value={String(page)}
              className="h-7 text-[12px]"
              onChange={(event) => setPage(Number(event.target.value))}
            >
              {[1, 2, 3, 4, 5].map((value) => (
                <option key={value} value={value}>
                  第 {value} 页
                </option>
              ))}
            </Select>
            <Select
              aria-label="问财每页条数"
              value={String(perpage)}
              className="h-7 text-[12px]"
              onChange={(event) => setPerpage(Number(event.target.value))}
            >
              {[20, 50, 100].map((value) => (
                <option key={value} value={value}>
                  {value} 条/页
                </option>
              ))}
            </Select>
          </div>
        }
      >
        <ErrorLine error={wencai.isError ? wencai.error : null} />
        {wencai.isLoading && <Skeleton className="h-20 w-full" />}
        {wencai.data && wencaiRows.length === 0 && (
          <EmptyState title="暂无问财结果" hint="可尝试更明确的选股条件。" />
        )}
        {wencai.data && wencaiRows.length > 0 && wencaiColumns.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[720px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  {wencaiColumns.map((column) => (
                    <th key={column} className="py-1.5 pr-3 font-normal">
                      {column}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {wencaiRows.map((row, index) => {
                  const cells = Array.isArray(row)
                    ? row
                    : wencaiColumns.map(
                        (column) => (row as Record<string, unknown> | null)?.[column],
                      );
                  return (
                    <tr key={index} className="border-b border-line-soft/60 last:border-b-0">
                      {cells.map((cell, cellIndex) => (
                        <td key={cellIndex} className="py-1.5 pr-3 text-muted">
                          {plainValue(cell)}
                        </td>
                      ))}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </div>
  );
}
