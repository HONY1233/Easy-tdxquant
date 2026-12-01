// 实时行情通道。
//
// 协议上有两个硬约束决定了这里的形状：
//   1. 单次 quotes.subscribe 最多 100 个代码，超过直接被网关拒绝；
//   2. 每 100 个代码长期占用一条预留连接，所以自选池上限由 --stream-conns 决定。
// 因此订阅必须分批，分批的结果必须合并回同一张表，而不是一个批次一张表。
//
// 断开一律重连：控制台在采集/维护时会被重启，行情面板不该因此停在旧值上装作没事。
import { useEffect, useState } from "react";

/** 网关对单次 quotes.subscribe 的硬上限。 */
export const MAX_CODES_PER_SUBSCRIBE = 100;

/**
 * 连接存活超过这个时长才算「稳定」，此后断开才把退避归零。
 *
 * 为什么需要它：连接**建立**不等于连接**可用**。配额耗尽、上游拒绝、后端正在
 * 重启，都会给出「101 之后立刻 close」。若在 onopen 就把退避归零，这类失败会
 * 让客户端退化成每秒一次的重连风暴，而界面上只看得到状态在 connecting /
 * reconnecting 之间闪——和「正在恢复」长得一模一样。
 */
export const STABLE_CONNECTION_MS = 5_000;

export type StreamStatus = "idle" | "connecting" | "live" | "reconnecting";

export interface QuoteLevel {
  price: number;
  volume: number;
}

export interface Quote {
  code: string;
  exchange: string;
  last_price: number;
  last_close_price: number;
  open_price: number;
  high_price: number;
  low_price: number;
  /** 成交额，元 */
  amount: number;
  /** 成交量，手 */
  total_hand: number;
  /** 现手 */
  current_hand: number;
  /** 内盘，手 */
  inside_dish: number;
  /** 外盘，手 */
  outer_disc: number;
  /** HHMMSS，例如 94306 表示 09:43:06 */
  update_time_raw: number;
  buy_levels: QuoteLevel[];
  sell_levels: QuoteLevel[];
}

export interface SkippedCode {
  code: string;
  error: string;
}

/** 与后端 watch_codes 同一键：`{exchange}{code}`。 */
export function quoteKey(quote: Pick<Quote, "exchange" | "code">): string {
  return `${quote.exchange}${quote.code}`;
}

function streamUrl(): string {
  const scheme = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${scheme}//${window.location.host}/api/stream`;
}

interface StreamState {
  quotes: Record<string, Quote>;
  status: StreamStatus;
  error: string | null;
  skipped: SkippedCode[];
  /** 最近一次收到推送的本地时间，用来区分"通道活着"与"通道卡住" */
  lastPushAt: number | null;
}

const EMPTY: StreamState = {
  quotes: {},
  status: "idle",
  error: null,
  skipped: [],
  lastPushAt: null,
};

export function useQuoteStream(codes: string[], enabled: boolean): StreamState {
  const [state, setState] = useState<StreamState>(EMPTY);
  // 依赖数组里放字符串而不是数组：数组每次渲染都是新引用，会把连接重建一遍。
  const signature = codes.join(",");

  useEffect(() => {
    if (!enabled || signature === "") {
      setState(EMPTY);
      return;
    }
    const targets = signature.split(",").filter(Boolean);
    let disposed = false;
    let socket: WebSocket | null = null;
    let retry = 0;
    // 当前连接是什么时候建立的；0 表示此刻没有存活连接。用来判断断开的是
    // 「一条稳定连接」还是「刚连上就被关掉」。
    let connectedAt = 0;
    let timer: number | undefined;

    const connect = () => {
      if (disposed) return;
      setState((prev) => ({ ...prev, status: retry === 0 ? "connecting" : "reconnecting" }));
      const ws = new WebSocket(streamUrl());
      socket = ws;

      ws.onopen = () => {
        // 注意这里**不**重置 retry：一条刚建立就断掉的连接不该被当成恢复成功。
        // 退避在 onclose 里按存活时长决定是否归零。
        connectedAt = Date.now();
        setState((prev) => ({ ...prev, status: "live", error: null, skipped: [] }));
        for (let index = 0; index < targets.length; index += MAX_CODES_PER_SUBSCRIBE) {
          ws.send(
            JSON.stringify({
              method: "quotes.subscribe",
              params: { codes: targets.slice(index, index + MAX_CODES_PER_SUBSCRIBE) },
            }),
          );
        }
      };

      ws.onmessage = (event) => {
        const body = JSON.parse(event.data as string) as {
          event?: string;
          data?: Quote;
          error?: { message?: string };
          result?: { initial?: { records?: Quote[] }; skipped?: SkippedCode[] };
        };

        if (body.event === "quote" && body.data) {
          const quote = body.data;
          const key = quoteKey(quote);
          setState((prev) => ({
            ...prev,
            quotes: { ...prev.quotes, [key]: quote },
            lastPushAt: Date.now(),
          }));
          return;
        }
        if (body.error) {
          setState((prev) => ({ ...prev, error: body.error?.message ?? "行情通道报错" }));
          return;
        }
        const records = body.result?.initial?.records;
        if (records) {
          // 初始快照与推送走同一条合并路径：面板不该先空一屏再逐只亮起来。
          setState((prev) => {
            const merged = { ...prev.quotes };
            for (const record of records) merged[quoteKey(record)] = record;
            const skipped = body.result?.skipped ?? [];
            return {
              ...prev,
              quotes: merged,
              skipped: skipped.length ? skipped : prev.skipped,
              lastPushAt: Date.now(),
            };
          });
        }
      };

      ws.onclose = () => {
        if (disposed) return;
        // 只有存活够久的连接才把退避归零。连上就被关（配额耗尽、上游拒绝、
        // 后端重启中）如果也归零，退避会永远停在 1s，变成每秒一次的重连风暴。
        if (connectedAt !== 0 && Date.now() - connectedAt >= STABLE_CONNECTION_MS) {
          retry = 0;
        }
        connectedAt = 0;
        // 指数退避、上限 10s：控制台重启通常几秒就回来，长期离线也不该刷屏重连。
        const delay = Math.min(10_000, 1000 * 2 ** Math.min(retry, 4));
        retry += 1;
        setState((prev) => ({ ...prev, status: "reconnecting" }));
        timer = window.setTimeout(connect, delay);
      };

      // onerror 之后必定跟一个 onclose，状态只在那里改，避免两条路径互相覆盖。
      ws.onerror = () => undefined;
    };

    connect();
    return () => {
      disposed = true;
      if (timer !== undefined) window.clearTimeout(timer);
      socket?.close();
    };
  }, [signature, enabled]);

  return state;
}
