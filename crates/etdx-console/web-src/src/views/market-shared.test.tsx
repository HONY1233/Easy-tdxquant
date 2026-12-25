import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { MarketStatus } from "@/api/market";
import { StatusPanel } from "./market-shared";

function status(overrides: Partial<MarketStatus> = {}): MarketStatus {
  return {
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
    ...overrides,
  };
}

afterEach(cleanup);

describe("Market StatusPanel", () => {
  it("separates global cooldown from per-upstream short cooldown", () => {
    render(
      <StatusPanel
        status={status({
          cooldown_remaining_ms: 42000,
          global_cooldown_remaining_ms: 0,
          upstream_cooldowns: [
            { upstream: "eastmoney_delay", remaining_ms: 42000 },
            { upstream: "wencai", remaining_ms: 12000 },
          ],
        })}
      />,
    );
    expect(screen.getByText("部分来源冷却 2")).toBeTruthy();
    expect(
      screen.getByText("来源冷却：东方财富 push2delay 42s、问财 12s"),
    ).toBeTruthy();
    expect(screen.queryByText(/全源冷却/)).toBeNull();
    expect(screen.queryByText(/最近错误/)).toBeNull();
  });

  it("reports full cooldown and keeps legacy status fallback", () => {
    const { rerender } = render(
      <StatusPanel
        status={status({
          cooldown_remaining_ms: 15000,
          global_cooldown_remaining_ms: 15000,
          upstream_cooldowns: [],
          last_error: "operation deadline elapsed",
          last_error_at: 1_700_000_100,
        })}
      />,
    );
    expect(screen.getByText("全源冷却 15s")).toBeTruthy();
    expect(screen.getByText(/最近错误：operation deadline elapsed/)).toBeTruthy();

    rerender(<StatusPanel status={status({ cooldown_remaining_ms: 5000 })} />);
    expect(screen.getByText("全源冷却 5s")).toBeTruthy();
  });
});
