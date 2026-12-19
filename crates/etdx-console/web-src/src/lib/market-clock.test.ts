// 交易时段判定的边界测试。
//
// 这个模块存在的理由只有一个：让面板分得清「休市」和「通道故障」。所以测试的
// 重点不是「大致对」，而是**边界分钟**——11:29:59 与 11:30:00 之间错一分钟，
// 每天就会有 90 分钟的误报把真正的故障淹掉。
//
// 所有输入都用 UTC 表达。market-clock 内部显式指定 Asia/Shanghai，所以断言在
// 任何机器时区下都成立；「真的不受本地时区影响」另用 TZ=America/New_York 和
// TZ=UTC 跑同一组用例验证过，结论一致。
import { describe, expect, it } from "vitest";

import { SESSION_LABEL, isLiveSession, sessionPhase, type SessionPhase } from "./market-clock";

const CASES: Array<[utc: string, label: string, expected: SessionPhase]> = [
  ["2026-12-01T01:14:00Z", "周二 09:14 未开盘", "pre-open"],
  ["2026-12-01T01:15:00Z", "周二 09:15 竞价开始", "auction"],
  ["2026-12-01T01:24:59Z", "周二 09:24:59", "auction"],
  ["2026-12-01T01:25:00Z", "周二 09:25", "auction"],
  ["2026-12-01T01:29:59Z", "周二 09:29:59", "auction"],
  ["2026-12-01T01:30:00Z", "周二 09:30 开盘", "continuous"],
  ["2026-12-01T03:29:59Z", "周二 11:29:59 上午最后一分钟", "continuous"],
  ["2026-12-01T03:30:00Z", "周二 11:30 午休开始", "lunch"],
  ["2026-12-01T04:59:59Z", "周二 12:59:59 午休最后一分钟", "lunch"],
  ["2026-12-01T05:00:00Z", "周二 13:00 复牌", "continuous"],
  ["2026-12-01T06:59:59Z", "周二 14:59:59 收盘前最后一分钟", "continuous"],
  ["2026-12-01T07:00:00Z", "周二 15:00 收盘", "closed"],
  ["2026-12-01T15:59:00Z", "周二 23:59", "closed"],
  ["2026-11-30T00:30:00Z", "周一 08:30", "pre-open"],
  ["2026-12-05T02:00:00Z", "周六 10:00", "weekend"],
  ["2026-12-06T02:00:00Z", "周日 10:00", "weekend"],
];

describe("sessionPhase 边界", () => {
  it.each(CASES)("%s (%s) -> %s", (utc, _label, expected) => {
    expect(sessionPhase(new Date(utc))).toBe(expected);
  });
});

describe("isLiveSession", () => {
  it("只有集合竞价与连续竞价算「会推送」，其余时段陈旧度不能当故障", () => {
    const live = ([
      "weekend",
      "pre-open",
      "auction",
      "continuous",
      "lunch",
      "closed",
    ] as const).filter(isLiveSession);
    expect(live).toEqual(["auction", "continuous"]);
  });
});

describe("SESSION_LABEL", () => {
  it("六个 phase 都有标签，界面上不会出现 undefined", () => {
    const phases = ["weekend", "pre-open", "auction", "continuous", "lunch", "closed"] as const;
    for (const phase of phases) {
      expect(SESSION_LABEL[phase]).toBeTruthy();
    }
  });
});
