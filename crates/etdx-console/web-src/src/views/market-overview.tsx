// 市场雷达：情绪、板块热度、涨跌停池、人气榜与开盘啦/财联社风口面板。
import { useState } from "react";
import { Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { cn } from "@/components/ui/utils";
import {
  shanghaiDate,
  useMarketClsMainline,
  useMarketClsWind,
  useMarketClsWindStocks,
  useMarketEmotion,
  useMarketHotRank,
  useMarketKphEmotion,
  useMarketKphSectorRanking,
  useMarketKphSectorStocks,
  useMarketLimitDown,
  useMarketLimitUp,
  useMarketSectorHeat,
  useMarketSectorRotation,
  useMarketYesterdayLimitUp,
  useMarketZtReasons,
} from "@/api/market";
import {
  amount,
  changeTone,
  clockText,
  fixed2,
  Metric,
  percent,
  plainValue,
  scalarText,
  tagText,
  UP_DOWN_LABELS,
} from "./market-shared";

export function EmotionTab() {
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

export function SectorsTab() {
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

export function PoolTab({ kind }: { kind: PoolKind }) {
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

export function HotRankTab() {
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
