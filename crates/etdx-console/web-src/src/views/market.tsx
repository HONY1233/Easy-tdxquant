// 市场雷达：把公开的情绪、板块、涨跌停池和人气榜放在一个只读页里。
// 只在当前页签发起请求，后端 15s/60s 缓存 + 客户端限流，刷新也由用户手动触发。
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { PageHeader, Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { TabBar } from "@/components/tabs";
import { cn } from "@/components/ui/utils";
import { formatCn, formatDateTime } from "@/lib/format";
import {
  shanghaiDate,
  useMarketClsMainline,
  useMarketClsSectorIndustry,
  useMarketClsStockKline,
  useMarketClsStockTimeline,
  useMarketClsWind,
  useMarketClsWindStocks,
  useMarketEmChangeDetail,
  useMarketEmChanges,
  useMarketEmIndexQuotes,
  useMarketEmSectorStocks,
  useMarketEmSectors,
  useMarketEmStockBelongs,
  useMarketEmotion,
  useMarketHotRank,
  useMarketKphEmotion,
  useMarketKphLimitHistory,
  useMarketKphLimitLadder,
  useMarketKphLimitResumption,
  useMarketKphMarketReview,
  useMarketKphSectorRanking,
  useMarketKphSectorStocks,
  useMarketLimitDown,
  useMarketLimitUp,
  useMarketSectorHeat,
  useMarketSectorRotation,
  useMarketStatus,
  useMarketWencai,
  useMarketYesterdayLimitUp,
  useMarketZtReasons,
  type MarketScalar,
  type MarketStatus,
} from "@/api/market";

type TabId =
  | "emotion"
  | "sectors"
  | "indices"
  | "limit_up"
  | "limit_down"
  | "yesterday"
  | "review"
  | "changes"
  | "hot"
  | "stock";

const TABS = [
  { id: "emotion", label: "市场情绪" },
  { id: "sectors", label: "板块热度" },
  { id: "indices", label: "指数板块" },
  { id: "limit_up", label: "涨停池" },
  { id: "limit_down", label: "跌停池" },
  { id: "yesterday", label: "昨日涨停" },
  { id: "review", label: "历史复盘" },
  { id: "changes", label: "盘口异动" },
  { id: "hot", label: "人气榜" },
  { id: "stock", label: "个股工具" },
] as const satisfies readonly { id: TabId; label: string }[];

function scalarText(value: MarketScalar | undefined): string {
  if (value === null || value === undefined || value === "") return "—";
  return String(value);
}

function scalarNumber(value: MarketScalar | undefined): number | null {
  if (value === null || value === undefined || value === "") return null;
  const parsed = typeof value === "number" ? value : Number(value);
  return Number.isFinite(parsed) ? parsed : null;
}

function fixed2(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  return number === null ? "—" : number.toFixed(2);
}

function percent(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  if (number === null) return scalarText(value);
  return `${number > 0 ? "+" : ""}${number.toFixed(2)}%`;
}

function amount(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  return number === null ? scalarText(value) : formatCn(number);
}

function changeTone(value: MarketScalar | undefined): string {
  const number =
    scalarNumber(value) ??
    (typeof value === "string" ? Number(value.replace(/%$/, "").trim()) : null);
  if (number === null || !Number.isFinite(number) || number === 0) return "text-muted";
  return number > 0 ? "text-up" : "text-down";
}

function clockText(value: MarketScalar | undefined): string {
  const text = scalarText(value);
  if (text === "—") return text;
  const digits = text.replace(/\D/g, "");
  if (digits.length === 6) return `${digits.slice(0, 2)}:${digits.slice(2, 4)}:${digits.slice(4, 6)}`;
  return text;
}

function formatUnix(seconds: number | null): string {
  if (!seconds) return "—";
  return formatDateTime(new Date(seconds * 1000).toISOString());
}

function tagText(tag: Record<string, unknown>): string {
  const preferred = ["market_topic", "concept", "industry", "reason", "title"];
  const parts: string[] = [];
  for (const key of preferred) {
    const value = tag[key];
    if (typeof value === "string" && value.trim()) parts.push(value.trim());
  }
  if (parts.length === 0) {
    for (const value of Object.values(tag)) {
      if (typeof value === "string" && value.trim()) parts.push(value.trim());
      else if (typeof value === "number") parts.push(String(value));
    }
  }
  return Array.from(new Set(parts)).join(" · ") || "—";
}

const UP_DOWN_LABELS: Record<string, string> = {
  rise_num: "上涨",
  fall_num: "下跌",
  flat_num: "平盘",
  limit_up_num: "涨停",
  limit_down_num: "跌停",
};

function StatusPanel({ status }: { status: MarketStatus | undefined }) {
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[11.5px] text-muted">
      <Badge
        tone={
          status && status.cooldown_remaining_ms > 0
            ? "err"
            : status?.last_error
              ? "warn"
              : "ok"
        }
      >
        {!status
          ? "读取中"
          : status.cooldown_remaining_ms > 0
            ? `冷却中 ${Math.ceil(status.cooldown_remaining_ms / 1000)}s`
            : status.last_error
              ? "最近有错误"
              : "正常"}
      </Badge>
      {status && (
        <>
          <span>间隔 {status.min_interval_ms} ms</span>
          <span>抖动 {status.jitter_percent}%</span>
          <span>重试 {status.max_retries} 次</span>
          <span>冷却 {Math.round(status.cooldown_ms / 1000)}s</span>
          <span>成功 {status.completed_requests} 次</span>
          <span>重试 {status.retries} 次</span>
          {status.last_success_at && <span>最近成功 {formatUnix(status.last_success_at)}</span>}
          {status.last_error && (
            <span className="text-up">
              最近错误：{status.last_error}
              {status.last_error_at ? `（${formatUnix(status.last_error_at)}）` : ""}
            </span>
          )}
        </>
      )}
    </div>
  );
}

export function MarketView() {
  const [tab, setTab] = useState<TabId>("emotion");
  const queryClient = useQueryClient();
  const status = useMarketStatus();

  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: ["market"] });
    void status.refetch();
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="03 / 市场雷达"
        title="市场雷达"
        note="只读聚合公开行情源：财联社、东方财富、开盘啦、同花顺与问财。服务端短缓存 + 统一限流，不会自动轮询上游；问财依赖第三方 Cookie 服务，仅手动查询；数据仅供参考。"
        actions={
          <Button variant="ghost" size="sm" onClick={refresh} disabled={status.isFetching}>
            {status.isFetching ? "刷新中…" : "刷新"}
          </Button>
        }
      />

      <TabBar tabs={TABS} value={tab} onChange={setTab} label="市场雷达视图" idPrefix="market" />

      <Panel
        title="限流与接口状态"
        hint="与新闻源独立计限；修改请到「设置 → 市场雷达」，重启控制台后生效"
        actions={
          <Button size="sm" variant="ghost" onClick={() => void status.refetch()}>
            刷新状态
          </Button>
        }
      >
        <ErrorLine error={status.isError ? status.error : null} />
        {status.isLoading ? <Skeleton className="h-5 w-full" /> : <StatusPanel status={status.data} />}
      </Panel>

      <div
        role="tabpanel"
        id={`market-panel-${tab}`}
        aria-labelledby={`market-tab-${tab}`}
      >
        {tab === "emotion" && <EmotionTab />}
        {tab === "sectors" && <SectorsTab />}
        {tab === "indices" && <IndicesSectorTab />}
        {tab === "limit_up" && <PoolTab kind="limit_up" />}
        {tab === "limit_down" && <PoolTab kind="limit_down" />}
        {tab === "yesterday" && <PoolTab kind="yesterday" />}
        {tab === "review" && <ReviewTab />}
        {tab === "changes" && <ChangesTab />}
        {tab === "hot" && <HotRankTab />}
        {tab === "stock" && <StockToolTab />}
      </div>
    </div>
  );
}

function EmotionTab() {
  const emotion = useMarketEmotion();
  const reasons = useMarketZtReasons();

  return (
    <div className="space-y-4">
      <Panel
        title="市场情绪"
        hint={emotion.data ? `来源：${emotion.data.source} · 财联社` : "财联社"}
      >
        <ErrorLine error={emotion.isError ? emotion.error : null} />
        {emotion.isLoading && <Skeleton className="h-24 w-full" />}
        {emotion.data && (
          <div className="space-y-3">
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 xl:grid-cols-6">
              <Metric label="市场温度" value={scalarText(emotion.data.market_degree)} />
              <Metric label="上涨占比" value={scalarText(emotion.data.up_ratio)} />
              <Metric label="赚钱效应" value={scalarText(emotion.data.profit_ratio)} />
              <Metric label="高开占比" value={scalarText(emotion.data.up_open_ratio)} />
              <Metric label="沪深两市成交额" value={amount(emotion.data.shsz_balance)} />
              <Metric
                label="较昨日变化"
                value={amount(emotion.data.shsz_balance_change_px)}
                tone={changeTone(emotion.data.shsz_balance_change_px)}
              />
            </div>

            {Object.keys(emotion.data.up_down_dis).length > 0 && (
              <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-[12px]">
                <span className="text-faint">涨跌分布</span>
                {Object.entries(emotion.data.up_down_dis).map(([key, value]) => (
                  <span key={key} className="text-muted">
                    {UP_DOWN_LABELS[key] ?? key}{" "}
                    <span className="font-mono text-fg">{scalarText(value)}</span>
                  </span>
                ))}
              </div>
            )}

            {emotion.data.limit_up_board.length > 0 && (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[520px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                      <th className="py-1.5 pr-3 font-normal">涨停梯队</th>
                      <th className="py-1.5 pr-3 font-normal">家数</th>
                      <th className="py-1.5 font-normal">连板率</th>
                    </tr>
                  </thead>
                  <tbody>
                    {emotion.data.limit_up_board.map((row) => (
                      <tr key={row.name} className="border-b border-line-soft/60 last:border-b-0">
                        <td className="py-1.5 pr-3 text-fg">{row.name}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">{scalarText(row.count)}</td>
                        <td className="py-1.5 font-mono text-muted">
                          {scalarText(row.continuous_rate)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}
      </Panel>

      <KphEmotionPanel />

      <Panel
        title="涨停原因"
        hint={reasons.data ? `来源：${reasons.data.source} · 财联社（仅当日）` : "财联社（仅当日）"}
      >
        <ErrorLine error={reasons.isError ? reasons.error : null} />
        {reasons.isLoading && <Skeleton className="h-24 w-full" />}
        {reasons.data && reasons.data.items.length === 0 && (
          <EmptyState title="暂无涨停原因" hint="非交易日或上游尚未更新时可能为空。" />
        )}
        {reasons.data && reasons.data.items.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[560px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">名称</th>
                  <th className="py-1.5 pr-3 font-normal">现价</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌</th>
                  <th className="py-1.5 font-normal">原因</th>
                </tr>
              </thead>
              <tbody>
                {reasons.data.items.map((item, index) => (
                  <tr
                    key={`${item.secu_code}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">{item.secu_code}</td>
                    <td className="py-1.5 pr-3 text-fg">{item.secu_name}</td>
                    <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.last_px)}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change))}>
                      {percent(item.change)}
                    </td>
                    <td className="py-1.5 text-muted">{item.up_reason || "—"}</td>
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

function SectorsTab() {
  const [days, setDays] = useState(4);
  const heat = useMarketSectorHeat();
  const rotation = useMarketSectorRotation(days);

  return (
    <div className="space-y-4">
      <Panel
        title="板块热度"
        hint={heat.data ? `来源：${heat.data.source} · 财联社` : "财联社"}
      >
        <ErrorLine error={heat.isError ? heat.error : null} />
        {heat.isLoading && <Skeleton className="h-24 w-full" />}
        {heat.data && heat.data.items.length === 0 && <EmptyState title="暂无板块热度数据" />}
        {heat.data && heat.data.items.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[600px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">排名</th>
                  <th className="py-1.5 pr-3 font-normal">板块</th>
                  <th className="py-1.5 pr-3 font-normal">当前热度</th>
                  <th className="py-1.5 pr-3 font-normal">排名变化</th>
                  <th className="py-1.5 font-normal">标记</th>
                </tr>
              </thead>
              <tbody>
                {heat.data.items.map((item) => (
                  <tr
                    key={String(item.plate_code ?? item.plate_name)}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.rank)}</td>
                    <td className="py-1.5 pr-3 text-fg">{scalarText(item.plate_name)}</td>
                    <td className="py-1.5 pr-3 font-mono text-fg">{scalarText(item.cur_heat)}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.rank_change))}>
                      {scalarText(item.rank_change)}
                    </td>
                    <td className="py-1.5">
                      {scalarText(item.is_new) === "1" ? (
                        <Badge tone="run">新进</Badge>
                      ) : (
                        <span className="text-faint">—</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>

      <Panel
        title="板块轮动"
        hint={rotation.data ? `来源：${rotation.data.source} · 最近 ${rotation.data.days} 个交易日` : "最近交易日"}
        actions={
          <Select
            aria-label="板块轮动天数"
            value={String(days)}
            className="h-7 text-[12px]"
            onChange={(event) => setDays(Number(event.target.value))}
          >
            {[3, 4, 5, 7, 10].map((value) => (
              <option key={value} value={value}>
                最近 {value} 日
              </option>
            ))}
          </Select>
        }
      >
        <ErrorLine error={rotation.isError ? rotation.error : null} />
        {rotation.isLoading && <Skeleton className="h-24 w-full" />}
        {rotation.data && rotation.data.items.length === 0 && (
          <EmptyState title="暂无板块轮动数据" />
        )}
        {rotation.data && rotation.data.items.length > 0 && (
          <div className="space-y-2.5">
            {rotation.data.items.map((day, index) => (
              <div
                key={`${scalarText(day.trade_date)}-${index}`}
                className="border-b border-line-soft/60 pb-2.5 last:border-b-0 last:pb-0"
              >
                <p className="mb-1.5 font-mono text-[11px] text-faint">
                  {scalarText(day.trade_date)}
                </p>
                <div className="flex flex-wrap gap-1.5">
                  {day.plates.map((plate, plateIndex) => (
                    <span
                      key={`${scalarText(plate.plate_code)}-${plateIndex}`}
                      className="inline-flex items-center gap-1.5 rounded-[3px] border border-line-soft bg-raised px-2 py-1 text-[11.5px]"
                    >
                      <span className="text-fg">{scalarText(plate.plate_name)}</span>
                      <span className={cn("font-mono", changeTone(plate.change))}>
                        {percent(plate.change)}
                      </span>
                    </span>
                  ))}
                </div>
              </div>
            ))}
          </div>
        )}
      </Panel>

      <KphSectorPanel />

      <ClsWindPanel />
    </div>
  );
}

type PoolKind = "limit_up" | "limit_down" | "yesterday";

function PoolTab({ kind }: { kind: PoolKind }) {
  const [date, setDate] = useState("");
  const limitUp = useMarketLimitUp(date, kind === "limit_up");
  const limitDown = useMarketLimitDown(date, kind === "limit_down");
  const yesterday = useMarketYesterdayLimitUp(date, kind === "yesterday");
  const query =
    kind === "limit_up" ? limitUp : kind === "limit_down" ? limitDown : yesterday;
  const title = kind === "limit_up" ? "涨停池" : kind === "limit_down" ? "跌停池" : "昨日涨停";
  const source = query.data ? `来源：${query.data.source} · 交易日 ${query.data.date}` : "东方财富";
  const items = query.data?.items ?? [];

  return (
    <Panel
      title={title}
      hint={source}
      actions={
        <label className="flex items-center gap-1.5 text-[11.5px] text-muted">
          交易日
          <Input
            type="date"
            aria-label={`${title}交易日期`}
            value={date}
            className="h-7 w-[132px] font-mono text-[12px]"
            onChange={(event) => setDate(event.target.value)}
          />
        </label>
      }
    >
      <ErrorLine error={query.isError ? query.error : null} />
      {query.isLoading && <Skeleton className="h-24 w-full" />}
      {query.data && items.length === 0 && (
        <EmptyState title={`${title}暂无数据`} hint="留空日期默认查询今日；非交易日可能为空。" />
      )}
      {query.data && items.length > 0 && kind === "limit_up" && (
        <LimitUpTable items={limitUp.data?.items ?? []} />
      )}
      {query.data && items.length > 0 && kind === "limit_down" && (
        <LimitDownTable items={limitDown.data?.items ?? []} />
      )}
      {query.data && items.length > 0 && kind === "yesterday" && (
        <YesterdayTable items={yesterday.data?.items ?? []} />
      )}
    </Panel>
  );
}

function LimitUpTable({ items }: { items: NonNullable<ReturnType<typeof useMarketLimitUp>["data"]>["items"] }) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full min-w-[980px] border-collapse text-[12px]">
        <thead>
          <tr className="border-b border-line-soft text-left text-[11px] text-faint">
            <th className="py-1.5 pr-3 font-normal">代码</th>
            <th className="py-1.5 pr-3 font-normal">名称</th>
            <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
            <th className="py-1.5 pr-3 font-normal">现价</th>
            <th className="py-1.5 pr-3 font-normal">连板</th>
            <th className="py-1.5 pr-3 font-normal">首封</th>
            <th className="py-1.5 pr-3 font-normal">最后封板</th>
            <th className="py-1.5 pr-3 font-normal">开板</th>
            <th className="py-1.5 pr-3 font-normal">换手</th>
            <th className="py-1.5 pr-3 font-normal">成交额</th>
            <th className="py-1.5 pr-3 font-normal">流通市值</th>
            <th className="py-1.5 pr-3 font-normal">板块</th>
            <th className="py-1.5 font-normal">涨停统计</th>
          </tr>
        </thead>
        <tbody>
          {items.map((item) => (
            <tr key={item.stock_code} className="border-b border-line-soft/60 last:border-b-0">
              <td className="py-1.5 pr-3 font-mono text-muted">{item.stock_code}</td>
              <td className="py-1.5 pr-3 text-fg">{item.stock_name}</td>
              <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                {percent(item.change_pct)}
              </td>
              <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
              <td className="py-1.5 pr-3 font-mono text-fg">{scalarText(item.continuous)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{clockText(item.first_zt_time)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{clockText(item.last_zt_time)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.open_times)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.turnover_rate)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.amount)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.circ_market)}</td>
              <td className="py-1.5 pr-3 text-muted">{item.sector || "—"}</td>
              <td className="py-1.5 font-mono text-muted">
                {scalarText(item.zt_days)}/{scalarText(item.zt_count)}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function LimitDownTable({ items }: { items: NonNullable<ReturnType<typeof useMarketLimitDown>["data"]>["items"] }) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full min-w-[840px] border-collapse text-[12px]">
        <thead>
          <tr className="border-b border-line-soft text-left text-[11px] text-faint">
            <th className="py-1.5 pr-3 font-normal">代码</th>
            <th className="py-1.5 pr-3 font-normal">名称</th>
            <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
            <th className="py-1.5 pr-3 font-normal">现价</th>
            <th className="py-1.5 pr-3 font-normal">连续跌停</th>
            <th className="py-1.5 pr-3 font-normal">封单额</th>
            <th className="py-1.5 pr-3 font-normal">最后跌停</th>
            <th className="py-1.5 pr-3 font-normal">换手</th>
            <th className="py-1.5 pr-3 font-normal">成交额</th>
            <th className="py-1.5 font-normal">板块</th>
          </tr>
        </thead>
        <tbody>
          {items.map((item) => (
            <tr key={item.stock_code} className="border-b border-line-soft/60 last:border-b-0">
              <td className="py-1.5 pr-3 font-mono text-muted">{item.stock_code}</td>
              <td className="py-1.5 pr-3 text-fg">{item.stock_name}</td>
              <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                {percent(item.change_pct)}
              </td>
              <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
              <td className="py-1.5 pr-3 font-mono text-fg">{scalarText(item.days)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.seal_amount)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{clockText(item.last_dt_time)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.turnover_rate)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.amount)}</td>
              <td className="py-1.5 text-muted">{item.sector || "—"}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function YesterdayTable({ items }: { items: NonNullable<ReturnType<typeof useMarketYesterdayLimitUp>["data"]>["items"] }) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full min-w-[900px] border-collapse text-[12px]">
        <thead>
          <tr className="border-b border-line-soft text-left text-[11px] text-faint">
            <th className="py-1.5 pr-3 font-normal">代码</th>
            <th className="py-1.5 pr-3 font-normal">名称</th>
            <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
            <th className="py-1.5 pr-3 font-normal">现价</th>
            <th className="py-1.5 pr-3 font-normal">昨日连板</th>
            <th className="py-1.5 pr-3 font-normal">昨日封板</th>
            <th className="py-1.5 pr-3 font-normal">开盘涨幅</th>
            <th className="py-1.5 pr-3 font-normal">换手</th>
            <th className="py-1.5 pr-3 font-normal">振幅</th>
            <th className="py-1.5 pr-3 font-normal">成交额</th>
            <th className="py-1.5 font-normal">板块</th>
          </tr>
        </thead>
        <tbody>
          {items.map((item) => (
            <tr key={item.stock_code} className="border-b border-line-soft/60 last:border-b-0">
              <td className="py-1.5 pr-3 font-mono text-muted">{item.stock_code}</td>
              <td className="py-1.5 pr-3 text-fg">{item.stock_name}</td>
              <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                {percent(item.change_pct)}
              </td>
              <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
              <td className="py-1.5 pr-3 font-mono text-fg">{scalarText(item.yesterday_cont)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{clockText(item.yesterday_time)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.open_ratio)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.turnover_rate)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{scalarText(item.amplitude)}</td>
              <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.amount)}</td>
              <td className="py-1.5 text-muted">{item.sector || "—"}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function HotRankTab() {
  const [limit, setLimit] = useState(100);
  const rank = useMarketHotRank(limit);

  return (
    <Panel
      title="同花顺人气榜"
      hint={rank.data ? `来源：${rank.data.source} · 仅榜单，不追加逐股行情请求` : "同花顺"}
      actions={
        <Select
          aria-label="人气榜条数"
          value={String(limit)}
          className="h-7 text-[12px]"
          onChange={(event) => setLimit(Number(event.target.value))}
        >
          {[20, 50, 100].map((value) => (
            <option key={value} value={value}>
              前 {value} 名
            </option>
          ))}
        </Select>
      }
    >
      <ErrorLine error={rank.isError ? rank.error : null} />
      {rank.isLoading && <Skeleton className="h-24 w-full" />}
      {rank.data && rank.data.items.length === 0 && <EmptyState title="暂无人气榜数据" />}
      {rank.data && rank.data.items.length > 0 && (
        <div className="overflow-x-auto">
          <table className="w-full min-w-[520px] border-collapse text-[12px]">
            <thead>
              <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                <th className="py-1.5 pr-3 font-normal">排名</th>
                <th className="py-1.5 pr-3 font-normal">代码</th>
                <th className="py-1.5 pr-3 font-normal">名称</th>
                <th className="py-1.5 font-normal">标签</th>
              </tr>
            </thead>
            <tbody>
              {rank.data.items.map((item) => (
                <tr key={`${item.rank}-${item.code}`} className="border-b border-line-soft/60 last:border-b-0">
                  <td className="py-1.5 pr-3 font-mono text-muted">{item.rank}</td>
                  <td className="py-1.5 pr-3 font-mono text-muted">{item.code}</td>
                  <td className="py-1.5 pr-3 text-fg">{item.name}</td>
                  <td className="py-1.5 text-muted">{tagText(item.tag)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Panel>
  );
}

function formatSeconds(value: MarketScalar | undefined): string {
  const number = scalarNumber(value);
  if (number === null || number < 0) return scalarText(value);
  const total = Math.floor(number);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

function plainValue(value: unknown): string {
  if (value === null || value === undefined || value === "") return "—";
  if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  if (Array.isArray(value)) {
    return value.map(plainValue).filter((item) => item !== "—").join(" / ") || "—";
  }
  return JSON.stringify(value);
}

function KphEmotionPanel() {
  const [date, setDate] = useState("");
  const query = useMarketKphEmotion(date);
  const data = query.data;

  return (
    <Panel
      title="开盘啦市场情绪"
      hint={
        data
          ? `来源：${data.source} · ${data.realtime ? "实时" : `历史 ${data.date}`}`
          : "开盘啦（留空为实时，历史日期走历史接口）"
      }
      actions={
        <Input
          type="date"
          aria-label="开盘啦情绪日期"
          value={date}
          className="h-7 w-[132px] font-mono text-[12px]"
          onChange={(event) => setDate(event.target.value)}
        />
      }
    >
      <ErrorLine error={query.isError ? query.error : null} />
      {query.isLoading && <Skeleton className="h-24 w-full" />}
      {data && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2 text-[12px]">
            <Badge tone="run">{scalarText(data.sign)}</Badge>
            <span className="text-muted">
              涨跌停：{scalarText(data.zt)} / {scalarText(data.dt)}
            </span>
            <span className="text-muted">
              实际：{scalarText(data.sjzt)} / {scalarText(data.sjdt)}
            </span>
            <span className="text-muted">
              ST：{scalarText(data.stzt)} / {scalarText(data.stdt)}
            </span>
          </div>
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-4 xl:grid-cols-6">
            <Metric label="上涨家数" value={scalarText(data.rise_num)} />
            <Metric label="下跌家数" value={scalarText(data.fall_num)} />
            <Metric label="平盘家数" value={scalarText(data.flat)} />
            <Metric label="两市成交额" value={scalarText(data.szln)} />
            <Metric label="全市场成交额" value={amount(data.qscln)} />
            <Metric label="昨日全市场" value={amount(data.q_zrcs)} />
          </div>
          <div className="space-y-1.5 text-[11.5px]">
            <div className="flex flex-wrap gap-x-3 gap-y-1">
              <span className="text-faint">涨幅分布</span>
              {Object.entries(data.rise_dist ?? {}).map(([key, value]) => (
                <span key={`rise-${key}`} className="text-muted">
                  +{key}% <span className="font-mono text-fg">{scalarText(value)}</span>
                </span>
              ))}
            </div>
            <div className="flex flex-wrap gap-x-3 gap-y-1">
              <span className="text-faint">跌幅分布</span>
              {Object.entries(data.fall_dist ?? {}).map(([key, value]) => (
                <span key={`fall-${key}`} className="text-muted">
                  {key}% <span className="font-mono text-fg">{scalarText(value)}</span>
                </span>
              ))}
            </div>
          </div>
        </div>
      )}
    </Panel>
  );
}

function KphSectorPanel() {
  const [date, setDate] = useState("");
  const [zsType, setZsType] = useState("industry");
  const [limit, setLimit] = useState(50);
  const [selected, setSelected] = useState<{ id: string; name: string } | null>(null);
  const [stockDate, setStockDate] = useState(() => shanghaiDate(-1));
  const ranking = useMarketKphSectorRanking(date, zsType, limit);
  const stocks = useMarketKphSectorStocks(
    selected?.id ?? "",
    stockDate,
    Boolean(selected),
  );

  return (
    <div className="space-y-4">
      <Panel
        title="开盘啦板块排行"
        hint={
          ranking.data
            ? `来源：${ranking.data.source} · ${ranking.data.realtime ? "实时" : ranking.data.date}`
            : "开盘啦"
        }
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              type="date"
              aria-label="开盘啦板块日期"
              value={date}
              className="h-7 w-[128px] font-mono text-[12px]"
              onChange={(event) => setDate(event.target.value)}
            />
            <Select
              aria-label="开盘啦板块类型"
              value={zsType}
              className="h-7 text-[12px]"
              onChange={(event) => setZsType(event.target.value)}
            >
              <option value="industry">行业</option>
              <option value="region">地域</option>
              <option value="selected">精选</option>
            </Select>
            <Select
              aria-label="开盘啦板块条数"
              value={String(limit)}
              className="h-7 text-[12px]"
              onChange={(event) => setLimit(Number(event.target.value))}
            >
              {[50, 100, 200].map((value) => (
                <option key={value} value={value}>
                  前 {value} 条
                </option>
              ))}
            </Select>
          </div>
        }
      >
        <ErrorLine error={ranking.isError ? ranking.error : null} />
        {ranking.isLoading && <Skeleton className="h-24 w-full" />}
        {ranking.data && ranking.data.items.length === 0 && (
          <EmptyState title="暂无开盘啦板块排行" />
        )}
        {ranking.data && ranking.data.items.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[860px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">排名</th>
                  <th className="py-1.5 pr-3 font-normal">板块</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">主力净流入</th>
                  <th className="py-1.5 pr-3 font-normal">5日净流入</th>
                  <th className="py-1.5 pr-3 font-normal">成交额</th>
                  <th className="py-1.5 pr-3 font-normal">换手</th>
                  <th className="py-1.5 pr-3 font-normal">家数</th>
                  <th className="py-1.5 font-normal">历史成分</th>
                </tr>
              </thead>
              <tbody>
                {ranking.data.items.map((item, index) => (
                  <tr
                    key={`${scalarText(item.plate_id)}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">{index + 1}</td>
                    <td className="py-1.5 pr-3 text-fg">{scalarText(item.plate_name)}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                      {percent(item.change_pct)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.net_inflow)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {amount(item.net_inflow_5d)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">{amount(item.amount)}</td>
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {scalarText(item.turnover_rate)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {scalarText(item.stock_count)}
                    </td>
                    <td className="py-1.5">
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() =>
                          setSelected({
                            id: scalarText(item.plate_id),
                            name: scalarText(item.plate_name),
                          })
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
        {ranking.data?.truncated && (
          <p className="mt-2 text-[11px] text-faint">结果已按条数截断，可提高条数或缩小范围。</p>
        )}
      </Panel>

      {selected && (
        <Panel
          title={`${selected.name} · 历史成分股`}
          hint={stocks.data ? `交易日 ${stocks.data.date}` : "仅支持历史日期（上海昨日及更早）"}
          actions={
            <Input
              type="date"
              aria-label="历史成分股日期"
              value={stockDate}
              className="h-7 w-[132px] font-mono text-[12px]"
              onChange={(event) => setStockDate(event.target.value)}
            />
          }
        >
          <ErrorLine error={stocks.isError ? stocks.error : null} />
          {stocks.isLoading && <Skeleton className="h-24 w-full" />}
          {stocks.data && stocks.data.items.length === 0 && (
            <EmptyState title="暂无历史成分股" />
          )}
          {stocks.data && stocks.data.items.length > 0 && (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[900px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">代码</th>
                    <th className="py-1.5 pr-3 font-normal">名称</th>
                    <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                    <th className="py-1.5 pr-3 font-normal">现价</th>
                    <th className="py-1.5 pr-3 font-normal">主力净额</th>
                    <th className="py-1.5 pr-3 font-normal">换手</th>
                    <th className="py-1.5 pr-3 font-normal">1日</th>
                    <th className="py-1.5 pr-3 font-normal">5日</th>
                    <th className="py-1.5 pr-3 font-normal">20日</th>
                    <th className="py-1.5 font-normal">标签</th>
                  </tr>
                </thead>
                <tbody>
                  {stocks.data.items.map((item, index) => (
                    <tr
                      key={`${scalarText(item.code)}-${index}`}
                      className="border-b border-line-soft/60 last:border-b-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-muted">
                        {scalarText(item.code)}
                      </td>
                      <td className="py-1.5 pr-3 text-fg">{scalarText(item.name)}</td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                        {percent(item.change_pct)}
                      </td>
                      <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
                      <td className="py-1.5 pr-3 font-mono text-muted">
                        {amount(item.main_net)}
                      </td>
                      <td className="py-1.5 pr-3 font-mono text-muted">
                        {scalarText(item.turnover_rate)}
                      </td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.chg_1d))}>
                        {percent(item.chg_1d)}
                      </td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.chg_5d))}>
                        {percent(item.chg_5d)}
                      </td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.chg_20d))}>
                        {percent(item.chg_20d)}
                      </td>
                      <td className="py-1.5 text-muted">{plainValue(item.tags)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {stocks.data?.truncated && (
            <p className="mt-2 text-[11px] text-faint">成分股超过单次上限，结果已截断。</p>
          )}
        </Panel>
      )}
    </div>
  );
}

function ClsWindPanel() {
  const wind = useMarketClsWind();
  const mainline = useMarketClsMainline();
  const [plate, setPlate] = useState<{ code: string; name: string } | null>(null);
  const stocks = useMarketClsWindStocks(plate?.code ?? "", Boolean(plate));

  return (
    <div className="space-y-4">
      <Panel
        title="财联社今日风口"
        hint={wind.data ? `来源：${wind.data.source} · 点击板块查看风口个股` : "财联社"}
      >
        <ErrorLine error={wind.isError ? wind.error : null} />
        {wind.isLoading && <Skeleton className="h-20 w-full" />}
        {wind.data && wind.data.items.length === 0 && <EmptyState title="暂无今日风口" />}
        {wind.data && wind.data.items.length > 0 && (
          <div className="space-y-2">
            {wind.data.items.map((item) => (
              <div
                key={scalarText(item.plate_code)}
                className="flex flex-wrap items-center gap-2 border-b border-line-soft/60 pb-2 last:border-b-0 last:pb-0"
              >
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() =>
                    setPlate({
                      code: scalarText(item.plate_code),
                      name: scalarText(item.plate_name),
                    })
                  }
                >
                  {scalarText(item.plate_name)}
                </Button>
                <span className="text-[11.5px] text-muted">{scalarText(item.catalyst)}</span>
              </div>
            ))}
          </div>
        )}
      </Panel>

      {plate && (
        <Panel
          title={`${plate.name} · 风口个股`}
          hint={stocks.data ? `来源：${stocks.data.source}` : "财联社"}
        >
          <ErrorLine error={stocks.isError ? stocks.error : null} />
          {stocks.isLoading && <Skeleton className="h-20 w-full" />}
          {stocks.data && stocks.data.items.length === 0 && (
            <EmptyState title="暂无风口个股" />
          )}
          {stocks.data && stocks.data.items.length > 0 && (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[520px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">代码</th>
                    <th className="py-1.5 pr-3 font-normal">名称</th>
                    <th className="py-1.5 pr-3 font-normal">现价</th>
                    <th className="py-1.5 pr-3 font-normal">涨跌</th>
                    <th className="py-1.5 font-normal">连板</th>
                  </tr>
                </thead>
                <tbody>
                  {stocks.data.items.map((item) => (
                    <tr
                      key={scalarText(item.secu_code)}
                      className="border-b border-line-soft/60 last:border-b-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-muted">
                        {scalarText(item.secu_code)}
                      </td>
                      <td className="py-1.5 pr-3 text-fg">{scalarText(item.secu_name)}</td>
                      <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.last_px)}</td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change))}>
                        {percent(item.change)}
                      </td>
                      <td className="py-1.5 font-mono text-muted">
                        {scalarText(item.continuous)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Panel>
      )}

      <Panel
        title="财联社盘面主线"
        hint={mainline.data ? `来源：${mainline.data.source}` : "财联社"}
      >
        <ErrorLine error={mainline.isError ? mainline.error : null} />
        {mainline.isLoading && <Skeleton className="h-20 w-full" />}
        {mainline.data && (
          <pre className="max-h-[260px] overflow-auto rounded-[3px] border border-line-soft bg-raised p-2 font-mono text-[11px] whitespace-pre-wrap text-muted">
            {JSON.stringify(mainline.data.data, null, 2)}
          </pre>
        )}
      </Panel>
    </div>
  );
}

type ReviewSection = "history" | "ladder" | "review" | "resumption";

function ReviewTab() {
  const [date, setDate] = useState(() => shanghaiDate(-1));
  const [section, setSection] = useState<ReviewSection>("history");
  const [kind, setKind] = useState("limit_up");
  const [limit, setLimit] = useState(50);
  const history = useMarketKphLimitHistory(date, kind, limit, section === "history");
  const ladder = useMarketKphLimitLadder(date, section === "ladder");
  const review = useMarketKphMarketReview(date, 30, 1, section === "review");
  const resumption = useMarketKphLimitResumption(date, 100, 1, section === "resumption");

  return (
    <div className="space-y-4">
      <Panel
        title="开盘啦历史复盘"
        hint="历史接口仅支持上海昨日及更早；共用市场雷达限流器，按需加载当前视图"
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              type="date"
              aria-label="历史复盘日期"
              value={date}
              className="h-7 w-[132px] font-mono text-[12px]"
              onChange={(event) => setDate(event.target.value)}
            />
            <Select
              aria-label="历史复盘视图"
              value={section}
              className="h-7 text-[12px]"
              onChange={(event) => setSection(event.target.value as ReviewSection)}
            >
              <option value="history">涨跌停/风标池</option>
              <option value="ladder">涨停梯队</option>
              <option value="review">盘面梳理</option>
              <option value="resumption">涨停复盘</option>
            </Select>
            {section === "history" && (
              <>
                <Select
                  aria-label="历史涨跌停类型"
                  value={kind}
                  className="h-7 text-[12px]"
                  onChange={(event) => setKind(event.target.value)}
                >
                  <option value="limit_up">涨停</option>
                  <option value="limit_down">跌停</option>
                  <option value="wind_vane">风标</option>
                </Select>
                <Select
                  aria-label="历史涨跌停条数"
                  value={String(limit)}
                  className="h-7 text-[12px]"
                  onChange={(event) => setLimit(Number(event.target.value))}
                >
                  {[50, 100, 200, 500].map((value) => (
                    <option key={value} value={value}>
                      前 {value} 条
                    </option>
                  ))}
                </Select>
              </>
            )}
          </div>
        }
      >
        {section === "history" && (
          <>
            <ErrorLine error={history.isError ? history.error : null} />
            {history.isLoading && <Skeleton className="h-24 w-full" />}
            {history.data && history.data.items.length === 0 && (
              <EmptyState title="暂无历史涨跌停数据" />
            )}
            {history.data && history.data.items.length > 0 && (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[980px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                      <th className="py-1.5 pr-3 font-normal">代码</th>
                      <th className="py-1.5 pr-3 font-normal">名称</th>
                      <th className="py-1.5 pr-3 font-normal">封板时间</th>
                      <th className="py-1.5 pr-3 font-normal">开板时间</th>
                      <th className="py-1.5 pr-3 font-normal">封单额</th>
                      <th className="py-1.5 pr-3 font-normal">连板/标签</th>
                      <th className="py-1.5 pr-3 font-normal">题材</th>
                      <th className="py-1.5 pr-3 font-normal">原因</th>
                      <th className="py-1.5 pr-3 font-normal">换手</th>
                      <th className="py-1.5 font-normal">流通市值</th>
                    </tr>
                  </thead>
                  <tbody>
                    {history.data.items.map((item, index) => (
                      <tr
                        key={`${scalarText(item.code)}-${index}`}
                        className="border-b border-line-soft/60 last:border-b-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.code)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{scalarText(item.name)}</td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {formatSeconds(item.limit_time)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {formatSeconds(item.open_time)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {amount(item.seal_amount)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {[item.limit_count, item.limit_tag]
                            .map((value) => scalarText(value))
                            .filter((value) => value !== "—")
                            .join(" / ") || "—"}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">{plainValue(item.themes)}</td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.reason)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.turnover_rate)}
                        </td>
                        <td className="py-1.5 font-mono text-muted">
                          {amount(item.market_cap)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            {history.data?.truncated && (
              <p className="mt-2 text-[11px] text-faint">结果已按条数截断。</p>
            )}
          </>
        )}

        {section === "ladder" && (
          <>
            <ErrorLine error={ladder.isError ? ladder.error : null} />
            {ladder.isLoading && <Skeleton className="h-24 w-full" />}
            {ladder.data && ladder.data.items.length === 0 && (
              <EmptyState title="暂无涨停梯队" />
            )}
            {ladder.data && ladder.data.items.length > 0 && (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[900px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                      <th className="py-1.5 pr-3 font-normal">代码</th>
                      <th className="py-1.5 pr-3 font-normal">名称</th>
                      <th className="py-1.5 pr-3 font-normal">连板</th>
                      <th className="py-1.5 pr-3 font-normal">封板时间</th>
                      <th className="py-1.5 pr-3 font-normal">板块</th>
                      <th className="py-1.5 pr-3 font-normal">封单</th>
                      <th className="py-1.5 pr-3 font-normal">人气</th>
                      <th className="py-1.5 pr-3 font-normal">板块涨停数</th>
                      <th className="py-1.5 font-normal">换手</th>
                    </tr>
                  </thead>
                  <tbody>
                    {ladder.data.items.map((item, index) => (
                      <tr
                        key={`${scalarText(item.code)}-${index}`}
                        className="border-b border-line-soft/60 last:border-b-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.code)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{scalarText(item.name)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">
                          {scalarText(item.continuous)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {formatSeconds(item.limit_time_seconds)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.sector_name)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.big_order_seal)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.popularity)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.sector_limit_up_count)}
                        </td>
                        <td className="py-1.5 font-mono text-muted">
                          {scalarText(item.turnover)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </>
        )}

        {section === "review" && (
          <>
            <ErrorLine error={review.isError ? review.error : null} />
            {review.isLoading && <Skeleton className="h-24 w-full" />}
            {review.data && review.data.items.length === 0 && (
              <EmptyState title="暂无盘面梳理" />
            )}
            {review.data && review.data.items.length > 0 && (
              <div className="space-y-2.5">
                {review.data.items.map((item, index) => (
                  <div
                    key={`${scalarText(item.time_min)}-${index}`}
                    className="border-b border-line-soft/60 pb-2.5 last:border-b-0 last:pb-0"
                  >
                    <div className="flex flex-wrap items-center gap-2 text-[12px]">
                      <span className="font-mono text-faint">
                        {scalarText(item.time_min)}
                      </span>
                      <Badge tone="run">{scalarText(item.tag_name)}</Badge>
                      <span className="text-fg">{scalarText(item.sector_name)}</span>
                      <span className="text-[11.5px] text-muted">
                        {scalarText(item.tag_shuxing)}
                      </span>
                    </div>
                    <p className="mt-1 text-[12px] text-muted">
                      {scalarText(item.detail)}
                    </p>
                    {item.stocks.length > 0 && (
                      <p className="mt-1 text-[11.5px] text-faint">
                        {item.stocks
                          .map((stock) => `${scalarText(stock.code)} ${scalarText(stock.name)}`)
                          .join(" · ")}
                      </p>
                    )}
                  </div>
                ))}
              </div>
            )}
          </>
        )}

        {section === "resumption" && (
          <>
            <ErrorLine error={resumption.isError ? resumption.error : null} />
            {resumption.isLoading && <Skeleton className="h-24 w-full" />}
            {resumption.data && (
              <div className="space-y-3">
                {Object.keys(resumption.data.nums).length > 0 && (
                  <div className="flex flex-wrap gap-x-3 gap-y-1 text-[11.5px] text-muted">
                    {Object.entries(resumption.data.nums).map(([key, value]) => (
                      <span key={key}>
                        {key} <span className="font-mono text-fg">{plainValue(value)}</span>
                      </span>
                    ))}
                  </div>
                )}
                {resumption.data.items.length === 0 && <EmptyState title="暂无涨停复盘" />}
                {resumption.data.items.map((group, index) => (
                  <div
                    key={`${scalarText(group.sector_code)}-${index}`}
                    className="border-b border-line-soft/60 pb-2.5 last:border-b-0 last:pb-0"
                  >
                    <p className="mb-1.5 text-[12px] text-fg">
                      {scalarText(group.sector_name)}
                    </p>
                    <div className="space-y-1">
                      {group.stocks.map((stock, stockIndex) => (
                        <div
                          key={`${scalarText(stock.code)}-${stockIndex}`}
                          className="flex flex-wrap items-center gap-2 text-[11.5px]"
                        >
                          <span className="font-mono text-muted">
                            {scalarText(stock.code)}
                          </span>
                          <span className="text-fg">{scalarText(stock.name)}</span>
                          <span className="text-muted">
                            {scalarText(stock.continuous_desc)}
                          </span>
                          <span className="text-faint">
                            {scalarText(stock.reason_tag)}
                          </span>
                          <span className="text-faint">
                            {scalarText(stock.reason_detail)}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </Panel>
    </div>
  );
}

const CHANGE_TYPES = [
  { value: "8201", label: "火箭发射" },
  { value: "8202", label: "快速反弹" },
  { value: "8203", label: "加速下跌" },
  { value: "8204", label: "高台跳水" },
  { value: "8193", label: "大笔买入" },
  { value: "8194", label: "大笔卖出" },
  { value: "8205", label: "封涨停板" },
  { value: "8206", label: "封跌停板" },
  { value: "8207", label: "打开跌停板" },
  { value: "8208", label: "打开涨停板" },
  { value: "64", label: "有大买盘" },
  { value: "128", label: "有大卖盘" },
  { value: "8209", label: "竞价上涨" },
  { value: "8210", label: "竞价下跌" },
  { value: "8211", label: "高开5日线" },
  { value: "8212", label: "低开5日线" },
  { value: "8213", label: "向上缺口" },
  { value: "8214", label: "向下缺口" },
  { value: "8215", label: "60日新高" },
  { value: "8216", label: "60日新低" },
  { value: "8217", label: "60日大幅上涨" },
  { value: "8218", label: "60日大幅下跌" },
] as const;

function ChangesTab() {
  const [changeType, setChangeType] = useState("8201");
  const [filterSt, setFilterSt] = useState(true);
  const [limit, setLimit] = useState(200);
  const [selected, setSelected] = useState<{
    code: string;
    name: string;
    market: string;
  } | null>(null);
  const changes = useMarketEmChanges(changeType, filterSt, limit);
  const detail = useMarketEmChangeDetail(
    selected?.code ?? "",
    selected?.market ?? "",
    "",
    Boolean(selected),
  );

  return (
    <div className="space-y-4">
      <Panel
        title="东方财富盘口异动"
        hint={
          changes.data
            ? `来源：${changes.data.source} · ${changes.data.change_type_name}`
            : "东方财富"
        }
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Select
              aria-label="盘口异动类型"
              value={changeType}
              className="h-7 text-[12px]"
              onChange={(event) => {
                setChangeType(event.target.value);
                setSelected(null);
              }}
            >
              {CHANGE_TYPES.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.value} {item.label}
                </option>
              ))}
            </Select>
            <Select
              aria-label="盘口异动过滤ST"
              value={filterSt ? "true" : "false"}
              className="h-7 text-[12px]"
              onChange={(event) => setFilterSt(event.target.value === "true")}
            >
              <option value="true">过滤 ST/北交</option>
              <option value="false">不过滤</option>
            </Select>
            <Select
              aria-label="盘口异动条数"
              value={String(limit)}
              className="h-7 text-[12px]"
              onChange={(event) => setLimit(Number(event.target.value))}
            >
              {[50, 200, 500, 2000].map((value) => (
                <option key={value} value={value}>
                  前 {value} 条
                </option>
              ))}
            </Select>
          </div>
        }
      >
        <ErrorLine error={changes.isError ? changes.error : null} />
        {changes.isLoading && <Skeleton className="h-24 w-full" />}
        {changes.data && changes.data.items.length === 0 && (
          <EmptyState title="暂无盘口异动" hint="非交易时段或该类型暂无触发。" />
        )}
        {changes.data && changes.data.items.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[640px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">时间</th>
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">名称</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">异动</th>
                  <th className="py-1.5 font-normal">详情</th>
                </tr>
              </thead>
              <tbody>
                {changes.data.items.map((item, index) => (
                  <tr
                    key={`${item.stock_code}-${item.time}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {clockText(item.time)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {item.stock_code}
                    </td>
                    <td className="py-1.5 pr-3 text-fg">{item.stock_name}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                      {percent(item.change_pct)}
                    </td>
                    <td className="py-1.5 pr-3 text-muted">{item.change_type_name}</td>
                    <td className="py-1.5">
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() =>
                          setSelected({
                            code: item.stock_code,
                            name: item.stock_name,
                            market: scalarText(item.market),
                          })
                        }
                      >
                        查看
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {changes.data?.truncated && (
          <p className="mt-2 text-[11px] text-faint">结果已按条数截断。</p>
        )}
      </Panel>

      {selected && (
        <Panel
          title={`${selected.name} · 异动详情`}
          hint={`代码 ${selected.code} · 市场 ${selected.market}`}
        >
          <ErrorLine error={detail.isError ? detail.error : null} />
          {detail.isLoading && <Skeleton className="h-20 w-full" />}
          {detail.data && detail.data.items.length === 0 && (
            <EmptyState title="暂无当日异动详情" />
          )}
          {detail.data && detail.data.items.length > 0 && (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[480px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">时间</th>
                    <th className="py-1.5 pr-3 font-normal">类型</th>
                    <th className="py-1.5 pr-3 font-normal">价格</th>
                    <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                    <th className="py-1.5 font-normal">成交量</th>
                  </tr>
                </thead>
                <tbody>
                  {detail.data.items.map((item, index) => (
                    <tr
                      key={`${scalarText(item.time)}-${index}`}
                      className="border-b border-line-soft/60 last:border-b-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-muted">
                        {clockText(item.time)}
                      </td>
                      <td className="py-1.5 pr-3 text-fg">{item.type_name}</td>
                      <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                        {percent(item.change_pct)}
                      </td>
                      <td className="py-1.5 font-mono text-muted">
                        {scalarText(item.volume)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Panel>
      )}
    </div>
  );
}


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

function IndicesSectorTab() {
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
                    <td className="py-1.5 text-muted">{item.sector_name}</td>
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
                    <td className="py-1.5 pr-3 text-fg">{scalarText(item.secu_name)}</td>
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

function StockToolTab() {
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

function Metric({ label, value, tone }: { label: string; value: string; tone?: string }) {
  return (
    <div className="rounded-[3px] border border-line-soft bg-raised px-2.5 py-2">
      <p className="text-[10.5px] text-faint">{label}</p>
      <p className={cn("mt-0.5 font-mono text-[15px] text-fg", tone)}>{value}</p>
    </div>
  );
}
