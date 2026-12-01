// 真实后端联调：真 WebSocket + 真 hook，不用假 socket。
//
// 假 socket 证明的是「收到这样的帧，状态机怎么变」；这份证明的是**真实的帧就长这样**。
// 两者之间那道缝——event 名、字段名、initial.records 的形状、坏码的 skipped 结构——
// 只有真连一次才能验，而它恰恰是最容易在协议漂移时静默错掉的地方。
//
// 默认跳过（它要求本机有实例在跑，不适合无条件的门禁）。要跑：
//   ELTDX_LIVE=1 npm test -- quote-stream.live
// 前提：
//   ./target/release/eltdx-console --port 8790 --stream-conns 2 --db ~/quotes-demo.db
// 且自选池里有 sz000001。
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { LiveWebSocket } from "./live-websocket";
import { useQuoteStream } from "./quote-stream";

const LIVE = process.env.ELTDX_LIVE !== undefined;
const CODE = "sz000001";

describe.skipIf(!LIVE)("真实后端联调", () => {
  beforeAll(() => {
    // 只在联调文件里替换 WebSocket 实现。生产代码原样，只是 jsdom 那个不兼容的
    // 实现被换成能跑通的包装（见 live-websocket.ts）。
    vi.stubGlobal("WebSocket", LiveWebSocket);
  });

  beforeEach(() => {
    LiveWebSocket.reset();
  });

  // 必须显式 cleanup：@testing-library/react 的自动清理依赖全局 afterEach，
  // 而本项目没开 vitest globals，所以它不会自动注册。少了这一步，每个用例的
  // hook 都不会卸载，连接继续占着 stream_conns 的配额，后面的用例连订阅都拿不到
  // 数据——看起来像产品缺陷，其实是测试泄漏。
  afterEach(async () => {
    cleanup();
    // 服务端释放配额是异步的（要等它看到 Close 帧），给一小段时间。
    await new Promise((resolve) => setTimeout(resolve, 300));
  });

  it(
    "连上通道并解出真实报价，字段与 Quote 接口一致",
    async () => {
      const { result } = renderHook(() => useQuoteStream([CODE], true));

      await waitFor(() => expect(result.current.status).toBe("live"), { timeout: 10_000 });

      // 盘中才有推送。收盘后这里会超时——那是时段问题，不是缺陷。
      await waitFor(() => expect(result.current.quotes[CODE]).toBeDefined(), { timeout: 30_000 });

      const quote = result.current.quotes[CODE];
      // 逐字段验，而不是只 prove 键存在：协议漂移时字段名会变，键还是在。
      expect(quote.code).toBe("000001");
      expect(quote.exchange).toBe("sz");
      expect(typeof quote.last_price).toBe("number");
      expect(quote.last_price).toBeGreaterThan(0);
      expect(typeof quote.update_time_raw).toBe("number");
      expect(quote.update_time_raw).toBeGreaterThan(0);
      expect(Array.isArray(quote.buy_levels)).toBe(true);
      expect(Array.isArray(quote.sell_levels)).toBe(true);
      expect(result.current.lastPushAt).not.toBeNull();
      expect(result.current.error).toBeNull();
    },
    45_000,
  );

  it(
    "价格会随时间变动——冻结的通道会反复重发同一快照",
    async () => {
      const { result } = renderHook(() => useQuoteStream([CODE], true));
      await waitFor(() => expect(result.current.quotes[CODE]).toBeDefined(), { timeout: 30_000 });

      const first = result.current.quotes[CODE].update_time_raw;

      // 只要有一次 update_time_raw 前进就说明数据在刷新，而不是重放缓存。
      await waitFor(() => expect(result.current.quotes[CODE].update_time_raw).toBeGreaterThan(first), {
        timeout: 40_000,
      });
    },
    60_000,
  );

  it(
    "单个坏码直接报错，而不是假装订阅成功",
    async () => {
      // 实测：只订阅一个不可订阅的代码时，后端返回 error（ok:false），
      // 而不是 result.skipped —— 因为整批失败、没有"剩下的"可以保留。
      // 关键是不能静默成功：面板必须知道这条路走不通。
      const { result } = renderHook(() => useQuoteStream(["sz000004"], true));

      await waitFor(() => expect(result.current.error).not.toBeNull(), { timeout: 20_000 });
      expect(result.current.error).toContain("precision");
      expect(Object.keys(result.current.quotes)).toHaveLength(0);
    },
    40_000,
  );

  it(
    "混合订阅时坏码进 skipped，好码正常出数据",
    async () => {
      const { result } = renderHook(() => useQuoteStream([CODE, "sz000004"], true));

      await waitFor(() => expect(result.current.skipped.length).toBeGreaterThan(0), {
        timeout: 20_000,
      });
      expect(result.current.skipped[0]?.code).toContain("000004");
      expect(result.current.skipped[0]?.error).toBeTruthy();
      // 坏码不能连累好码
      await waitFor(() => expect(result.current.quotes[CODE]).toBeDefined(), { timeout: 20_000 });
    },
    50_000,
  );

  it(
    "客户端关闭是干净的：close code 不是 1006",
    async () => {
      const { result, unmount } = renderHook(() => useQuoteStream([CODE], true));
      await waitFor(() => expect(result.current.status).toBe("live"), { timeout: 10_000 });

      const socket = LiveWebSocket.instances.at(-1);
      unmount();

      await waitFor(() => expect(socket?.closeCode).toBeDefined(), { timeout: 10_000 });
      // 1006 表示异常关闭（对端没收到 Close 帧）。服务端已改成主动发 Close 帧，
      // 所以这里应该是 1000 或 1005。
      expect(socket?.closeCode).not.toBe(1006);
    },
    30_000,
  );
});
