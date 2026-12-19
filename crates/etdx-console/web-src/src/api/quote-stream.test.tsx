// 实时通道的行为测试。
//
// 这里要证伪的是面板最容易被忽略的一类故障：**连接能建立，但立刻被关**。
// 配额耗尽、上游拒绝、后端正在重启，都会给出「101 之后马上 close」。
// 如果退避在这种情形下被重置，客户端就变成每秒一次的重连风暴——而界面上
// 只看得到状态在 connecting / reconnecting 之间闪。
import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  MAX_CODES_PER_SUBSCRIBE,
  STABLE_CONNECTION_MS,
  quoteKey,
  useQuoteStream,
  type Quote,
} from "./quote-stream";

interface FakeMessage {
  data: string;
}

/** 可被测试驱动的 WebSocket 替身：不自动 open，由用例决定何时 open / close。 */
class FakeSocket {
  static instances: FakeSocket[] = [];

  onopen: (() => void) | null = null;
  onmessage: ((event: FakeMessage) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;

  readonly sent: string[] = [];
  closed = false;

  constructor(public readonly url: string) {
    FakeSocket.instances.push(this);
  }

  send(data: string) {
    this.sent.push(data);
  }

  close() {
    this.closed = true;
    this.onclose?.();
  }

  open() {
    this.onopen?.();
  }

  /** 服务端主动关闭（不是客户端 close）。 */
  serverClose() {
    this.onclose?.();
  }

  emit(payload: unknown) {
    this.onmessage?.({ data: JSON.stringify(payload) });
  }

  static reset() {
    FakeSocket.instances = [];
  }
}

function makeQuote(code: string, lastPrice: number, exchange = "sz"): Quote {
  return {
    code,
    exchange,
    last_price: lastPrice,
    last_close_price: 0,
    open_price: 0,
    high_price: 0,
    low_price: 0,
    amount: 0,
    total_hand: 0,
    current_hand: 0,
    inside_dish: 0,
    outer_disc: 0,
    update_time_raw: 0,
    buy_levels: [],
    sell_levels: [],
  };
}

/** 让 hook 建立第一条连接。 */
function connectFirst(): FakeSocket {
  const socket = FakeSocket.instances.at(-1);
  if (!socket) throw new Error("hook 没有建立连接");
  return socket;
}

beforeEach(() => {
  FakeSocket.reset();
  vi.stubGlobal("WebSocket", FakeSocket as unknown as typeof WebSocket);
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("重连退避", () => {
  it("连上即断时退避必须递增，不能停在 1s", async () => {
    const { result } = renderHook(() => useQuoteStream(["sz000001"], true));
    expect(FakeSocket.instances).toHaveLength(1);

    // 第一次：连上，立刻被服务端关掉
    const first = connectFirst();
    act(() => {
      first.open();
      first.serverClose();
    });
    expect(result.current.status).toBe("reconnecting");

    // 1s 后重连（首次退避 1s，正确）
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(FakeSocket.instances).toHaveLength(2);

    // 第二次同样是连上即断
    const second = connectFirst();
    act(() => {
      second.open();
      second.serverClose();
    });

    // 关键断言：这一次必须等 2s，而不是又来 1s。
    // 若 onopen 无条件重置退避，这里会立刻多出第三个 socket。
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(FakeSocket.instances).toHaveLength(2);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(FakeSocket.instances).toHaveLength(3);
  });

  it("退避有上限，不会无限增长", async () => {
    renderHook(() => useQuoteStream(["sz000001"], true));

    // 连续 8 次连上即断，每次都推进到下一次重连
    for (let i = 0; i < 8; i += 1) {
      const socket = connectFirst();
      act(() => {
        socket.open();
        socket.serverClose();
      });
      const expected = Math.min(10_000, 1000 * 2 ** Math.min(i, 4));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(expected);
      });
    }

    const socket = connectFirst();
    act(() => {
      socket.open();
      socket.serverClose();
    });
    // 第 9 次之后仍应是 10s 封顶：推进 9.9s 不产生新连接，10s 才产生
    const before = FakeSocket.instances.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(9_900);
    });
    expect(FakeSocket.instances).toHaveLength(before);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    expect(FakeSocket.instances).toHaveLength(before + 1);
  });

  it("稳定存活过后断开，退避归零，立即快速重连", async () => {
    renderHook(() => useQuoteStream(["sz000001"], true));

    // 先制造一次连上即断，把退避推到 2s
    const first = connectFirst();
    act(() => {
      first.open();
      first.serverClose();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });

    // 这一次连接稳定存活超过阈值
    const stable = connectFirst();
    act(() => {
      stable.open();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(STABLE_CONNECTION_MS);
    });
    act(() => {
      stable.serverClose();
    });

    // 归零后应回到 1s
    const before = FakeSocket.instances.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(FakeSocket.instances).toHaveLength(before + 1);
  });
});

describe("订阅与合并", () => {
  it("超过 100 只时按 100 分批订阅", () => {
    const codes = Array.from({ length: 250 }, (_, index) => `sz${String(index).padStart(6, "0")}`);
    renderHook(() => useQuoteStream(codes, true));

    const socket = connectFirst();
    act(() => {
      socket.open();
    });

    expect(socket.sent).toHaveLength(3);
    const batches = socket.sent.map(
      (raw) => (JSON.parse(raw) as { params: { codes: string[] } }).params.codes,
    );
    expect(batches.map((batch) => batch.length)).toEqual([
      MAX_CODES_PER_SUBSCRIBE,
      MAX_CODES_PER_SUBSCRIBE,
      50,
    ]);
    // 不能重复也不能漏
    expect(batches.flat()).toEqual(codes);
  });

  it("初始快照与后续推送合并进同一张表", () => {
    const { result } = renderHook(() => useQuoteStream(["sz000001", "sh600000"], true));
    const socket = connectFirst();
    act(() => {
      socket.open();
    });

    act(() => {
      socket.emit({
        result: { initial: { records: [makeQuote("000001", 12.1), makeQuote("600000", 10.2, "sh")] } },
      });
    });
    expect(Object.keys(result.current.quotes).sort()).toEqual(["sh600000", "sz000001"]);
    expect(result.current.quotes["sz000001"].last_price).toBe(12.1);

    // 推送只更新其中一只，另一只必须还在
    act(() => {
      socket.emit({ event: "quote", data: makeQuote("000001", 12.34) });
    });
    expect(result.current.quotes["sz000001"].last_price).toBe(12.34);
    expect(result.current.quotes["sh600000"].last_price).toBe(10.2);
  });

  it("被跳过的代码会暴露出来，不是静默丢掉", () => {
    const { result } = renderHook(() => useQuoteStream(["sz000001"], true));
    const socket = connectFirst();
    act(() => {
      socket.open();
    });

    act(() => {
      socket.emit({
        result: {
          initial: { records: [makeQuote("000001", 12.1)] },
          skipped: [{ code: "sz000004", error: "not subscribed" }],
        },
      });
    });
    expect(result.current.skipped).toEqual([{ code: "sz000004", error: "not subscribed" }]);
  });

  it("收到推送会刷新 lastPushAt，供面板判断通道是否卡住", () => {
    const { result } = renderHook(() => useQuoteStream(["sz000001"], true));
    const socket = connectFirst();
    act(() => {
      socket.open();
    });
    expect(result.current.lastPushAt).toBeNull();

    act(() => {
      socket.emit({ event: "quote", data: makeQuote("000001", 12.1) });
    });
    expect(result.current.lastPushAt).not.toBeNull();
  });

  it("服务端报错写入 error 而不是丢掉", () => {
    const { result } = renderHook(() => useQuoteStream(["sz000001"], true));
    const socket = connectFirst();
    act(() => {
      socket.open();
    });

    act(() => {
      socket.emit({ error: { message: "subscription limit reached" } });
    });
    expect(result.current.error).toBe("subscription limit reached");
  });
});

describe("生命周期", () => {
  it("卸载时关闭 socket，且不再重连", async () => {
    const { unmount } = renderHook(() => useQuoteStream(["sz000001"], true));
    const socket = connectFirst();
    act(() => {
      socket.open();
    });

    unmount();
    expect(socket.closed).toBe(true);

    // 已卸载：任何定时器都不该再拉起连接
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(FakeSocket.instances).toHaveLength(1);
  });

  it("enabled=false 时不建立连接", () => {
    const { result } = renderHook(() => useQuoteStream(["sz000001"], false));
    expect(FakeSocket.instances).toHaveLength(0);
    expect(result.current.status).toBe("idle");
  });

  it("代码列表为空时不建立连接", () => {
    renderHook(() => useQuoteStream([], true));
    expect(FakeSocket.instances).toHaveLength(0);
  });

  it("代码列表变化会重建连接，而不是往旧连接上追加订阅", () => {
    const { rerender } = renderHook(({ codes }) => useQuoteStream(codes, true), {
      initialProps: { codes: ["sz000001"] },
    });
    const first = connectFirst();
    act(() => {
      first.open();
    });
    expect(FakeSocket.instances).toHaveLength(1);

    rerender({ codes: ["sz000001", "sh600000"] });
    expect(first.closed).toBe(true);
    expect(FakeSocket.instances).toHaveLength(2);
  });
});

describe("quoteKey", () => {
  it("与后端 watch_codes 使用同一形式：交易所前缀 + 代码", () => {
    expect(quoteKey({ code: "000001", exchange: "sz" })).toBe("sz000001");
    expect(quoteKey({ code: "600000", exchange: "sh" })).toBe("sh600000");
  });
});
