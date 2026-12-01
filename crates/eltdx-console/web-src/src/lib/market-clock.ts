// A 股交易时段判定。
//
// 用途只有一个：让实时面板分得清「休市」与「通道故障」。面板的陈旧度指示只看
// 推送间隔，而午休、收盘后、周末本来就没有推送——不区分就会每天红上 90 分钟，
// 把真正的通道故障淹掉。
//
// **已知限制**：这里只有星期与时段，没有交易日历，法定节假日会被判成盘中。
// 这是刻意的取舍：宁可节假日显示成「盘中但没有数据」，也不要把正常交易日误判
// 成休市、从而把真实的故障藏起来。要精确就得接交易所日历，属于后续工作。

export type SessionPhase =
  | "weekend"
  | "pre-open"
  | "auction"
  | "continuous"
  | "lunch"
  | "closed";

interface Clock {
  /** 0 = 周日 */
  weekday: number;
  /** 当日分钟数 */
  minutes: number;
}

// 时间必须在交易所时区算：操作者的机器可能不在 UTC+8，用本地时间会在
// 时区偏移上直接错判整个时段。
function shanghaiClock(now: Date): Clock {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: "Asia/Shanghai",
    weekday: "short",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  }).formatToParts(now);
  const pick = (type: string) => parts.find((part) => part.type === type)?.value ?? "";
  const weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].indexOf(pick("weekday"));
  // hour12:false 在某些实现下会把午夜给成 24，归一到 0 点。
  const hour = Number(pick("hour")) % 24;
  const minute = Number(pick("minute"));
  return { weekday, minutes: hour * 60 + minute };
}

export function sessionPhase(now: Date = new Date()): SessionPhase {
  const { weekday, minutes } = shanghaiClock(now);
  if (weekday <= 0 || weekday >= 6) return "weekend";
  if (minutes < 9 * 60 + 15) return "pre-open";
  if (minutes < 9 * 60 + 30) return "auction";
  if (minutes < 11 * 60 + 30) return "continuous";
  if (minutes < 13 * 60) return "lunch";
  if (minutes < 15 * 60) return "continuous";
  return "closed";
}

/** 会产生推送的时段：集合竞价与连续竞价。 */
export function isLiveSession(phase: SessionPhase): boolean {
  return phase === "auction" || phase === "continuous";
}

export const SESSION_LABEL: Record<SessionPhase, string> = {
  weekend: "周末休市",
  "pre-open": "未开盘",
  auction: "集合竞价",
  continuous: "连续竞价",
  lunch: "午间休市",
  closed: "已收盘",
};
