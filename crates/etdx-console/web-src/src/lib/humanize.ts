// 把采集错误的原始文本翻成一句人话。
//
// 运维页只给人看摘要，原文收在折叠区：既能一眼判断“是网络还是数据格式”，
// 又不会把堆栈糊在页面上。

export interface HumanError {
  summary: string;
  raw: string;
}

const RULES: { pattern: RegExp; summary: string }[] = [
  { pattern: /timed? ?out|timeout|deadline|超时/i, summary: "数据源响应超时，稍后会自动重试" },
  {
    pattern: /connection|connect|network|unreachable|refused|reset|断网|连接/i,
    summary: "连不上数据源，请检查网络或稍后重试",
  },
  { pattern: /429|rate.?limit|too many|限流|频繁/i, summary: "请求过于频繁，已触发限流" },
  {
    pattern: /401|403|auth|token|permission|forbidden|unauthorized|权限|登录/i,
    summary: "数据源拒绝访问，请检查账号或权限",
  },
  {
    pattern: /no space|disk|sqlite.*full|readonly|read-only|磁盘|只读/i,
    summary: "磁盘空间不足或数据库只读",
  },
  {
    pattern: /parse|decode|invalid|unexpected|malformed|格式|解码/i,
    summary: "数据格式异常，可能是上游接口变化",
  },
  { pattern: /cancel|取消/i, summary: "运行被取消" },
];

export function humanizeError(raw: string | null | undefined): HumanError {
  const text = (raw ?? "").trim();
  if (!text) return { summary: "没有记录到错误详情", raw: "" };
  const hit = RULES.find((rule) => rule.pattern.test(text));
  return { summary: hit?.summary ?? "采集失败，展开可查看原始错误", raw: text };
}
