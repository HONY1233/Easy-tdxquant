import { useEffect, useState } from "react";
import { PageHeader, Panel, ErrorLine, EmptyState } from "@/components/panel";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { notify } from "@/components/toast";
import { cn } from "@/components/ui/utils";
import { formatCn } from "@/lib/format";
import { SESSION_LABEL, isLiveSession, sessionPhase } from "@/lib/market-clock";
import { useAddWatchCode, useRemoveWatchCode, useWatchlist } from "@/api/watchlist";
import {
  MAX_CODES_PER_SUBSCRIBE,
  useQuoteStream,
  type Quote,
  type StreamStatus,
} from "@/api/quote-stream";

// 自选池 + 实时行情。
//
// 两个状态必须能一眼分开：通道活着、以及通道活着但数据不动。后者在界面上长得
// 跟前者一模一样（表格填满、数字都在），所以面板显式显示"最近一次推送距今多久"，
// 超过阈值就变色——这正是当初判断 WS 实现是否成立时用的同一条判据。

const STATUS_LABEL: Record<StreamStatus, string> = {
  idle: "未连接",
  connecting: "连接中",
  live: "实时",
  reconnecting: "重连中",
};

/** 推送间隔在 3 秒量级；超过这个秒数没有新数据就该被看出来。 */
const STALE_SECONDS = 15;

function formatPrice(value: number | undefined): string {
  // 0 表示当日还没有成交（集合竞价前），不是"价格为 0 元"。
  if (value === undefined || value === 0) return "—";
  return value.toFixed(2);
}

/** update_time_raw 是 HHMMSS 整数：94306 → 09:43:06。 */
function formatUpdateTime(raw: number | undefined): string {
  if (!raw) return "—";
  const text = String(raw).padStart(6, "0");
  return `${text.slice(0, 2)}:${text.slice(2, 4)}:${text.slice(4, 6)}`;
}

function changeTone(value: number | null): string {
  if (value === null || value === 0) return "text-muted";
  return value > 0 ? "text-up" : "text-down";
}

function useSecondTick(enabled: boolean): number {
  const [tick, setTick] = useState(() => Date.now());
  useEffect(() => {
    if (!enabled) return;
    const timer = window.setInterval(() => setTick(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [enabled]);
  return tick;
}

export function QuotesView() {
  const watchlist = useWatchlist();
  const addCode = useAddWatchCode();
  const removeCode = useRemoveWatchCode();
  const [draft, setDraft] = useState("");
  const [draftNote, setDraftNote] = useState("");
  const [selected, setSelected] = useState<string | null>(null);

  const entries = watchlist.data?.codes ?? [];
  const codes = entries.map((entry) => entry.code);
  const mounted = watchlist.data?.mounted ?? false;
  const capacity = watchlist.data?.capacity ?? null;
  const stream = useQuoteStream(codes, mounted);

  const tick = useSecondTick(true);
  const phase = sessionPhase(new Date(tick));
  const live = isLiveSession(phase);
  const ageSeconds = stream.lastPushAt ? Math.floor((tick - stream.lastPushAt) / 1000) : null;
  // 休市时段本来就没有推送，把它算成故障会让指示每天红 90 分钟以上，真正的
  // 通道故障反而被淹掉。只有盘中才把陈旧度当信号。
  const stale = live && ageSeconds !== null && ageSeconds > STALE_SECONDS;

  const groups = Math.ceil(codes.length / MAX_CODES_PER_SUBSCRIBE);
  const totalGroups = capacity === null ? null : Math.ceil(capacity / MAX_CODES_PER_SUBSCRIBE);

  // 选中项被删掉后回落到第一只，避免盘口停在一只已不在池里的代码上。
  const activeKey = selected && codes.includes(selected) ? selected : (codes[0] ?? null);
  const active = activeKey ? stream.quotes[activeKey] : undefined;

  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    const code = draft.trim();
    if (!code) return;
    addCode.mutate(
      { code, note: draftNote.trim() || undefined },
      {
        onSuccess: (result) => {
          setDraft("");
          setDraftNote("");
          notify(`${result.code} ${result.created ? "已加入自选" : "备注已更新"}`, "ok");
        },
        onError: (error) => notify(error instanceof Error ? error.message : String(error), "err"),
      },
    );
  };

  const remove = (code: string) => {
    removeCode.mutate(code, {
      onSuccess: () => notify(`${code} 已移出自选`, "ok"),
      onError: (error) => notify(error instanceof Error ? error.message : String(error), "err"),
    });
  };

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="06 / 行情大屏"
        title="自选池"
        note={`实时推送。每 ${MAX_CODES_PER_SUBSCRIBE} 只占用一条预留连接，同一份连接预算由所有标签页共用。`}
        actions={
          <span className="inline-flex items-center gap-1.5 text-[11.5px]">
            <span
              className={cn(
                "size-1.5 rounded-full",
                stream.status !== "live" ? "bg-faint" : stale ? "bg-up" : "bg-down",
              )}
            />
            <span
              className={cn(
                stream.status !== "live" ? "text-muted" : stale ? "text-up" : "text-fg",
              )}
            >
              {STATUS_LABEL[stream.status]}
            </span>
            <span className="text-faint">·</span>
            <span className={live ? "text-fg" : "text-faint"}>{SESSION_LABEL[phase]}</span>
            {totalGroups !== null && (
              <span className="font-mono text-faint">
                {codes.length} 只 · {groups}/{totalGroups} 条连接
              </span>
            )}
            {stream.status === "live" && live && ageSeconds !== null && (
              <span className={stale ? "text-up" : "text-faint"}>{ageSeconds}s 前推送</span>
            )}
          </span>
        }
      />

      {!watchlist.isLoading && !mounted && (
        <p className="rounded-[3px] border border-primary/40 bg-primary/5 px-3 py-2 text-[12px] text-primary">
          控制台启动时没有预留行情连接，实时端点未挂载。用
          <span className="mx-1 font-mono">--stream-conns 2</span>
          重启即可启用（采集可用的连接数会相应减少）。
        </p>
      )}

      <ErrorLine error={watchlist.error} />
      <ErrorLine error={stream.error} />

      {stream.skipped.length > 0 && (
        <p className="rounded-[3px] border border-up/40 bg-up/5 px-3 py-2 text-[12px] text-up">
          网关拒绝对 {stream.skipped.length} 只代码推送：
          {stream.skipped.map((item) => item.code).join("、")}
        </p>
      )}

      <div className="grid gap-4 xl:grid-cols-[280px_1fr]">
        <Panel title="池内代码" hint={entries.length ? `${entries.length} 只` : undefined}>
          <form onSubmit={submit} className="mb-3 space-y-1.5">
            <div className="flex gap-1.5">
              <Input
                value={draft}
                onChange={(event) => setDraft(event.target.value)}
                placeholder="000001 或 sz000001"
                className="h-7 min-w-0 flex-1 font-mono text-[12px]"
                aria-label="证券代码"
              />
              <Button size="sm" type="submit" disabled={addCode.isPending || !draft.trim()}>
                加入
              </Button>
            </div>
            <Input
              value={draftNote}
              onChange={(event) => setDraftNote(event.target.value)}
              placeholder="备注（可选，如：底仓）"
              className="h-7 text-[12px]"
              aria-label="备注"
            />
          </form>

          {entries.length === 0 ? (
            <EmptyState title="池子还是空的" hint="先加一只，行情面板会立刻订阅它。" />
          ) : (
            <ul className="divide-y divide-line-soft">
              {entries.map((entry) => {
                const quote = stream.quotes[entry.code];
                const delta =
                  quote && quote.last_price > 0 ? quote.last_price - quote.last_close_price : null;
                return (
                  <li
                    key={entry.code}
                    className={cn(
                      "group flex items-center gap-2 py-1.5 pr-1",
                      entry.code === activeKey && "bg-raised/60",
                    )}
                  >
                    <button
                      onClick={() => setSelected(entry.code)}
                      className="min-w-0 flex-1 text-left"
                    >
                      <span className="font-mono text-[12.5px] text-fg">{entry.code}</span>
                      {entry.note && (
                        <span className="ml-1.5 truncate text-[11px] text-faint">{entry.note}</span>
                      )}
                    </button>
                    <span className={cn("font-mono text-[12px] tabular-nums", changeTone(delta))}>
                      {formatPrice(quote?.last_price)}
                    </span>
                    <button
                      onClick={() => remove(entry.code)}
                      className="text-[11px] text-faint opacity-0 transition-opacity group-hover:opacity-100 hover:text-up"
                      aria-label={`移出 ${entry.code}`}
                    >
                      移除
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </Panel>

        <div className="space-y-4">
          <Panel
            title="实时报价"
            hint={codes.length ? `已订阅 ${codes.length} 只` : "池内没有代码"}
            bodyClassName="p-0"
          >
            {codes.length === 0 ? (
              <EmptyState title="没有可订阅的代码" hint="左侧加入代码后，这里按推送刷新。" />
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[720px] text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-[11px] text-faint">
                      <th className="px-3 py-1.5 text-left font-normal">代码</th>
                      <th className="px-2 py-1.5 text-right font-normal">最新</th>
                      <th className="px-2 py-1.5 text-right font-normal">涨跌</th>
                      <th className="px-2 py-1.5 text-right font-normal">涨跌幅</th>
                      <th className="px-2 py-1.5 text-right font-normal">开盘</th>
                      <th className="px-2 py-1.5 text-right font-normal">最高</th>
                      <th className="px-2 py-1.5 text-right font-normal">最低</th>
                      <th className="px-2 py-1.5 text-right font-normal">成交量</th>
                      <th className="px-2 py-1.5 text-right font-normal">成交额</th>
                      <th className="px-3 py-1.5 text-right font-normal">时间</th>
                    </tr>
                  </thead>
                  <tbody>
                    {codes.map((code) => {
                      const quote = stream.quotes[code];
                      const delta =
                        quote && quote.last_price > 0
                          ? quote.last_price - quote.last_close_price
                          : null;
                      const percent =
                        delta !== null && quote && quote.last_close_price > 0
                          ? (delta / quote.last_close_price) * 100
                          : null;
                      return (
                        <tr
                          key={code}
                          onClick={() => setSelected(code)}
                          className={cn(
                            "cursor-pointer border-b border-line-soft/60 hover:bg-raised/50",
                            code === activeKey && "bg-raised/40",
                          )}
                        >
                          <td className="px-3 py-1.5 font-mono text-fg">{code}</td>
                          <td className={cn("px-2 py-1.5 text-right font-mono tabular-nums", changeTone(delta))}>
                            {quote ? formatPrice(quote.last_price) : <span className="text-faint">等待推送</span>}
                          </td>
                          <td className={cn("px-2 py-1.5 text-right font-mono tabular-nums", changeTone(delta))}>
                            {delta === null ? "—" : delta.toFixed(2)}
                          </td>
                          <td className={cn("px-2 py-1.5 text-right font-mono tabular-nums", changeTone(delta))}>
                            {percent === null ? "—" : `${percent.toFixed(2)}%`}
                          </td>
                          <td className="px-2 py-1.5 text-right font-mono tabular-nums text-muted">
                            {formatPrice(quote?.open_price)}
                          </td>
                          <td className="px-2 py-1.5 text-right font-mono tabular-nums text-muted">
                            {formatPrice(quote?.high_price)}
                          </td>
                          <td className="px-2 py-1.5 text-right font-mono tabular-nums text-muted">
                            {formatPrice(quote?.low_price)}
                          </td>
                          <td className="px-2 py-1.5 text-right font-mono tabular-nums text-muted">
                            {quote ? formatCn(quote.total_hand) : "—"}
                          </td>
                          <td className="px-2 py-1.5 text-right font-mono tabular-nums text-muted">
                            {quote ? formatCn(quote.amount) : "—"}
                          </td>
                          <td className="px-3 py-1.5 text-right font-mono text-[11.5px] text-faint">
                            {formatUpdateTime(quote?.update_time_raw)}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </Panel>

          <div className="grid gap-4 lg:grid-cols-2">
            <Panel title="五档盘口" hint={activeKey ?? undefined}>
              {active ? (
                <OrderBook quote={active} />
              ) : (
                <EmptyState title="选中一只代码" hint="点击上方任意一行查看买卖五档。" />
              )}
            </Panel>

            <Panel title="当日统计" hint={activeKey ?? undefined}>
              {active ? (
                <dl className="grid grid-cols-2 gap-x-4 gap-y-1.5 text-[12px]">
                  <Stat label="昨收" value={formatPrice(active.last_close_price)} />
                  <Stat label="现手" value={formatCn(active.current_hand)} />
                  <Stat label="成交量" value={`${formatCn(active.total_hand)} 手`} />
                  <Stat label="成交额" value={`${formatCn(active.amount)} 元`} />
                  <Stat label="内盘" value={formatCn(active.inside_dish)} />
                  <Stat label="外盘" value={formatCn(active.outer_disc)} />
                </dl>
              ) : (
                <EmptyState title="暂无数据" hint="推送到达后自动填充。" />
              )}
            </Panel>
          </div>
        </div>
      </div>
    </div>
  );
}

function Stat({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-2 border-b border-line-soft/60 pb-1">
      <dt className="text-[11.5px] text-faint">{label}</dt>
      <dd className="font-mono text-[12px] tabular-nums text-fg">{value}</dd>
    </div>
  );
}

function OrderBook({ quote }: { quote: Quote }) {
  // sell_levels[0] 是卖一，自上而下应当先显示卖五，否则价格顺序是反的。
  const sells = quote.sell_levels.map((level, index) => ({ rank: index + 1, level })).reverse();
  const buys = quote.buy_levels.map((level, index) => ({ rank: index + 1, level }));

  return (
    <div className="space-y-0.5 font-mono text-[12px] tabular-nums">
      {sells.map(({ rank, level }) => (
        <div key={`sell-${rank}`} className="flex items-center gap-2">
          <span className="w-8 text-[11px] text-faint">卖{rank}</span>
          <span className="flex-1 text-right text-down">{formatPrice(level.price)}</span>
          <span className="w-20 text-right text-muted">{formatCn(level.volume)}</span>
        </div>
      ))}
      <div className="my-1 border-t border-line-soft" />
      {buys.map(({ rank, level }) => (
        <div key={`buy-${rank}`} className="flex items-center gap-2">
          <span className="w-8 text-[11px] text-faint">买{rank}</span>
          <span className="flex-1 text-right text-up">{formatPrice(level.price)}</span>
          <span className="w-20 text-right text-muted">{formatCn(level.volume)}</span>
        </div>
      ))}
    </div>
  );
}
