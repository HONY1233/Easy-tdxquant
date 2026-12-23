// 接出：把“给谁用”放在前面，通道名（REST / WS / MCP）不出现。
// 每个开关对应一个真实设置；关闭后后端该组路由返回 404，不是只改界面。
import { useMemo, useState } from "react";
import { PageHeader, Panel, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { StatusSwitch } from "@/components/status";
import { notify } from "@/components/toast";
import { useEgress, useEgressRateLimit, useEgressToggle } from "@/api/egress";
import { useBoardMembers, useBoards, type BoardCategory } from "@/api/boards";
import { DEMO_CODES, useAllAShares } from "@/api/quotes";
import { useQuoteStream } from "@/api/quote-stream";
import { useSecurity } from "@/api/security";
import { useWatchlist } from "@/api/watchlist";

function copyText(text: string) {
  if (navigator.clipboard && window.isSecureContext) {
    navigator.clipboard
      .writeText(text)
      .then(() => notify("已复制，去粘贴吧", "ok"))
      .catch(() => notify("复制失败，请手动选择", "err"));
    return;
  }
  notify("当前环境不支持一键复制，请手动选择", "err");
}

function ChannelCard({
  title,
  note,
  enabled,
  pending,
  calls,
  onToggle,
  children,
}: {
  title: string;
  note: string;
  enabled: boolean;
  pending: boolean;
  calls?: number | null;
  onToggle: (enabled: boolean) => void;
  children: React.ReactNode;
}) {
  return (
    <Panel className={enabled ? undefined : "opacity-75"}>
      <div className="flex items-start gap-2.5">
        <div className="min-w-0 flex-1">
          <h2 className="text-[13px] font-semibold text-fg">{title}</h2>
          <p className="mt-0.5 text-[11.5px] text-muted">{note}</p>
        </div>
        <StatusSwitch
          checked={enabled}
          disabled={pending}
          aria-label={`启用 ${title}`}
          onCheckedChange={onToggle}
        />
      </div>
      <div className="mt-3 space-y-2">{children}</div>
      <div className="mt-3 flex items-center gap-2">
        <Badge tone={enabled ? "ok" : "default"}>{enabled ? "已开启" : "已关闭"}</Badge>
        <span className="text-[11px] text-faint">只读，不会改动数据</span>
        {typeof calls === "number" && (
          <span className="ml-auto text-[11px] text-faint">近 7 天调用 {calls} 次</span>
        )}
      </div>
    </Panel>
  );
}

function Address({ value, enabled }: { value: string; enabled: boolean }) {
  return (
    <div className="flex items-center gap-2 rounded-[3px] border border-line-soft bg-bg px-2 py-1.5">
      <code className="min-w-0 flex-1 truncate font-mono text-[11px] text-muted">{value}</code>
      <Button size="sm" variant="ghost" disabled={!enabled} onClick={() => copyText(value)}>
        复制
      </Button>
    </div>
  );
}

const MCP_SNIPPET = `{
  "mcpServers": {
    "etdx": {
      "command": "etdx.exe",
      "args": ["mcp"]
    }
  }
}`;

export function EgressView() {
  const egress = useEgress();
  const toggle = useEgressToggle();
  const rateLimit = useEgressRateLimit();
  const security = useSecurity();
  const [demoOpen, setDemoOpen] = useState(false);
  const data = egress.data;
  const perMinute = data?.rate_limit?.per_minute ?? 60;

  const enabledCount = data
    ? [data.rest, data.csv, data.stream, data.quotes, data.mcp].filter((channel) => channel.enabled)
        .length
    : 0;

  const change = (channel: "rest" | "csv" | "stream" | "quotes" | "mcp", enabled: boolean) =>
    toggle.mutate(
      { channel, enabled },
      {
        onSuccess: () => notify(enabled ? "接出已开启" : "接出已关闭", "ok"),
        onError: (error) => notify(String(error), "err"),
      },
    );

  const csvBase = data?.csv.base_url ?? "";
  const restBase = data?.rest.base_url ?? "";
  const quoteUrl = data?.quotes.url ?? "";

  return (
    <div className="space-y-4">
      <PageHeader
        eyebrow="07 / 接出"
        title="把数据交给你的工具"
        note="打开开关，复制地址，粘到你平时用的软件里。接出永远是只读的，不会改动数据，也不会拖慢采集。"
        actions={
          data ? <Badge tone={enabledCount > 0 ? "ok" : "default"}>{enabledCount}/5 已开启</Badge> : undefined
        }
      />

      <ErrorLine error={egress.isError ? egress.error : null} />
      <ErrorLine error={toggle.isError ? toggle.error : null} />

      {data && (
        <div
          className="flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-[4px] border border-line bg-panel px-4 py-2.5 text-[11.5px] text-muted"
          aria-label="接出状态"
        >
          <span className="inline-flex items-center gap-1.5">
            <span
              className={
                "inline-block h-1.5 w-1.5 rounded-full " +
                (security.data?.active_remote ? "bg-primary" : "bg-down")
              }
            />
            {security.data?.active_remote ? "局域网开放" : "仅本机"}
            <code className="font-mono text-[10.5px] text-faint">
              {security.data?.active_remote ? `:${security.data.port}` : restBase || "127.0.0.1"}
            </code>
          </span>
          <span className="h-3 w-px bg-line" />
          <span>接入频率 {perMinute} 次/分钟</span>
          <span className="h-3 w-px bg-line" />
          <span>只限制接出与实时通道，控制台页面不受影响</span>
          <span className="ml-auto font-mono text-[10px] tracking-[0.1em] text-faint uppercase">
            {enabledCount}/5 通道开启
          </span>
        </div>
      )}

      {!data && !egress.isError && (
        <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
          {[0, 1, 2, 3].map((index) => (
            <Panel key={index}>
              <Skeleton className="h-4 w-40" />
              <Skeleton className="mt-2 h-3 w-56" />
              <Skeleton className="mt-4 h-8 w-full" />
            </Panel>
          ))}
        </div>
      )}

      {data && (
        <div className="grid grid-cols-2 gap-4 max-xl:grid-cols-1">
          <ChannelCard
            title="Excel / WPS 表格"
            note="复制链接，在浏览器打开就是 CSV，直接另存或用表格导入。"
            enabled={data.csv.enabled}
            pending={toggle.isPending}
            calls={data.csv.calls_7d}
            onToggle={(enabled) => change("csv", enabled)}
          >
            <Address
              value={`${csvBase}/api/export/klines?code=sh600519`}
              enabled={data.csv.enabled}
            />
            <p className="text-[11px] text-faint">
              文件名自带中文和日期；一次导多个数据集用
              <code className="mx-1 font-mono">/api/export/klines,quotes?format=zip</code>
              打成压缩包。
            </p>
          </ChannelCard>

          <ChannelCard
            title="Python / 自己的程序"
            note="一行 pandas 就能读，返回标准 CSV，不需要额外库。"
            enabled={data.rest.enabled}
            pending={toggle.isPending}
            calls={data.rest.calls_7d}
            onToggle={(enabled) => change("rest", enabled)}
          >
            <Address value={`${restBase}/api/data/klines`} enabled={data.rest.enabled} />
            <pre className="overflow-auto rounded-[3px] border border-line-soft bg-bg px-2 py-1.5 font-mono text-[11px] leading-relaxed text-muted">
              {`import pandas as pd\ndf = pd.read_csv("${restBase}/api/data/klines?code=sh600519&format=csv")\nprint(df.tail())`}
            </pre>
          </ChannelCard>

          <ChannelCard
            title="AI 助手（Claude / Cursor）"
            note="把命令填进 AI 工具的 MCP 设置，它就能直接查你的本地数据。"
            enabled={data.mcp.enabled}
            pending={toggle.isPending}
            calls={data.mcp.calls_7d}
            onToggle={(enabled) => change("mcp", enabled)}
          >
            <Address value="etdx.exe mcp" enabled={data.mcp.enabled} />
            <pre className="overflow-auto rounded-[3px] border border-line-soft bg-bg px-2 py-1.5 font-mono text-[11px] leading-relaxed text-muted">
              {MCP_SNIPPET}
            </pre>
            <div className="flex items-center gap-2">
              <Button size="sm" variant="ghost" onClick={() => copyText(MCP_SNIPPET)}>
                复制配置
              </Button>
              <span className="text-[11px] text-faint">
                Windows 用 etdx.exe；macOS / Linux 换成 etdx。工具清单在「MCP」页可逐个启停。
              </span>
            </div>
          </ChannelCard>

          <ChannelCard
            title="本地变更推送"
            note="用 WebSocket 订阅本地数据变更与采集进度，适合自己写实时同步程序。"
            enabled={data.stream.enabled}
            pending={toggle.isPending}
            calls={data.stream.calls_7d}
            onToggle={(enabled) => change("stream", enabled)}
          >
            <Address value={data.stream.url ?? ""} enabled={data.stream.enabled} />
            <p className="text-[11px] text-faint">
              只读本地变更日志，不占行情连接；订阅协议见接口目录中的
              <code className="mx-1 font-mono">/api/data/stream</code>。
            </p>
          </ChannelCard>

          <ChannelCard
            title="实时行情大屏"
            note="订阅后行情一有变化就推过来，适合盯盘页面或大屏。"
            enabled={data.quotes.enabled}
            pending={toggle.isPending}
            calls={data.quotes.calls_7d}
            onToggle={(enabled) => change("quotes", enabled)}
          >
            <Address value={quoteUrl} enabled={data.quotes.enabled} />
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="outline"
                disabled={!data.quotes.enabled}
                onClick={() => setDemoOpen(true)}
              >
                打开实时演示
              </Button>
              <span className="text-[11px] text-faint">不写代码，先确认通道是通的。</span>
            </div>
            <p className="text-[11px] text-faint">
              最多同时订阅 {data.quotes.capacity ?? 0} 只；关闭后预留连接会自动还给采集。
            </p>
            <p className="text-[11px] text-faint">
              程序接入先 POST {data.quotes.ticket_url ?? "/api/ws-ticket"} 换 30 秒一次性票据，再带
              ?ticket= 连接；票据绑定来源 IP、用一次就失效。
            </p>
          </ChannelCard>
        </div>
      )}

      <Panel title="接入频率" hint={`当前每分钟每台设备最多 ${perMinute} 次`}>
        <div className="flex flex-wrap gap-1">
          {[30, 60, 120, 300].map((value) => (
            <button
              key={value}
              type="button"
              aria-label={`每分钟 ${value} 次`}
              disabled={rateLimit.isPending}
              onClick={() =>
                rateLimit.mutate(value, {
                  onSuccess: () => notify(`已改为每分钟 ${value} 次`, "ok"),
                  onError: (error) => notify(String(error), "err"),
                })
              }
              className={
                "rounded-full border px-2.5 py-1 text-[11px] transition-colors disabled:opacity-50 " +
                (perMinute === value
                  ? "border-primary/50 bg-primary/10 text-primary"
                  : "border-line text-muted hover:text-fg")
              }
            >
              {value} 次/分
            </button>
          ))}
        </div>
        <p className="mt-2 text-[11.5px] text-muted">
          只限制数据接出与实时通道，控制台自己的页面不受影响。超限返回 429，并告知多少秒后重试。
        </p>
      </Panel>

      <Panel title="访问范围" hint="默认只允许这台电脑">
        <div className="flex flex-wrap items-center gap-2 text-[12.5px]">
          <span
            className={
              "h-2 w-2 rounded-full " + (security.data?.active_remote ? "bg-down" : "bg-line")
            }
          />
          <span className="text-fg">
            {security.data?.active_remote ? "已对局域网开放" : "仅本机"}
          </span>
          <code className="font-mono text-[11.5px] text-muted">
            {security.data?.active_remote
              ? `http://<本机局域网 IP>:${security.data?.port ?? "—"}`
              : restBase || "127.0.0.1"}
          </code>
          <Badge tone={security.data?.active_remote ? "warn" : "default"}>
            {security.data?.active_remote ? "局域网" : "回环"}
          </Badge>
          {security.data?.requires_restart && <Badge tone="warn">重启后生效</Badge>}
        </div>
        <p className="mt-2 text-[11.5px] text-muted">
          {security.data?.active_remote
            ? "同一网络的设备可以用令牌访问；接入仍需令牌，且写操作只接受同源请求。"
            : "控制台只监听 127.0.0.1，其他电脑和手机无法访问。需要跨设备时去「设置」开启局域网访问。"}
        </p>
      </Panel>

      {demoOpen && data && (
        <QuoteDemo
          enabled={data.quotes.enabled}
          capacity={data.quotes.capacity ?? 0}
          url={quoteUrl}
          onClose={() => setDemoOpen(false)}
        />
      )}
    </div>
  );
}

type DemoScope = "demo" | "watchlist" | "board" | "all";

const DEMO_SCOPES: { id: DemoScope; name: string }[] = [
  { id: "demo", name: "示例 5 只" },
  { id: "watchlist", name: "我的自选" },
  { id: "board", name: "关注板块" },
  { id: "all", name: "全部 A 股" },
];

const BOARD_CATEGORIES: BoardCategory[] = ["概念", "风格"];

/** 网关的 update_time_raw 是 94306 这样的 HHMMSS。 */
function clockOf(raw: number): string {
  const text = String(Math.trunc(raw)).padStart(6, "0");
  return `${text.slice(0, 2)}:${text.slice(2, 4)}:${text.slice(4, 6)}`;
}

/// 不写代码也能确认 WS 通道是通的：订阅、限容、关闭都在一个弹层里说清楚。
function QuoteDemo({
  enabled,
  capacity,
  url,
  onClose,
}: {
  enabled: boolean;
  capacity: number;
  url: string;
  onClose: () => void;
}) {
  const [scope, setScope] = useState<DemoScope>("demo");
  // null = 全选；数组 = 用户显式勾选。切换 scope 时保留，避免来回切就丢选择。
  const [picked, setPicked] = useState<string[] | null>(null);
  // 真实板块：分类 + 搜索 + 选中的板块 + 成分股勾选（null = 全选）。
  const [boardCategory, setBoardCategory] = useState<BoardCategory>("概念");
  const [boardKeyword, setBoardKeyword] = useState("");
  const [boardCode, setBoardCode] = useState<string | null>(null);
  const [boardPicked, setBoardPicked] = useState<string[] | null>(null);
  const watchlist = useWatchlist();
  const all = useAllAShares(scope === "all");
  const boardsQuery = useBoards(boardCategory, boardKeyword, scope === "board");
  const membersQuery = useBoardMembers(scope === "board" ? boardCode : null);

  const entries = watchlist.data?.codes ?? [];
  const selectedCodes = picked ?? entries.map((entry) => entry.code);
  const memberCodes = membersQuery.data?.items ?? [];
  const boardSelectedCodes = boardPicked ?? memberCodes;

  const requested = useMemo(() => {
    if (scope === "demo") return DEMO_CODES;
    if (scope === "watchlist") return selectedCodes;
    if (scope === "board") return boardSelectedCodes;
    return all.data ?? [];
  }, [scope, selectedCodes, boardSelectedCodes, all.data]);

  const codes = useMemo(() => {
    const limit = capacity > 0 ? capacity : Number.MAX_SAFE_INTEGER;
    return requested.slice(0, limit);
  }, [requested, capacity]);

  const toggleCode = (code: string) => {
    const next = selectedCodes.includes(code)
      ? selectedCodes.filter((item) => item !== code)
      : [...selectedCodes, code];
    setPicked(next);
  };

  const toggleBoardCode = (code: string) => {
    const next = boardSelectedCodes.includes(code)
      ? boardSelectedCodes.filter((item) => item !== code)
      : [...boardSelectedCodes, code];
    setBoardPicked(next);
  };

  const stream = useQuoteStream(codes, enabled && codes.length > 0);
  const used = codes.length;
  const percent = capacity > 0 ? Math.min(100, Math.round((used / capacity) * 100)) : 0;
  const statusText = !enabled
    ? "接出已关闭"
    : stream.status === "live"
      ? "推送中"
      : stream.status === "connecting"
        ? "连接中"
        : stream.status === "reconnecting"
          ? "重连中"
          : "等待启动";
  const truncated = requested.length > codes.length;
  const truncatedReason =
    scope === "all"
      ? `全部 A 股只推送前 ${capacity} 只，其余不会更新。`
      : scope === "board"
        ? `板块成分 ${requested.length} 只，只推送前 ${capacity} 只，其余不会更新。`
        : `容量上限 ${capacity} 只，超出的代码不会推送。`;

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-black/50 p-4"
      onClick={onClose}
    >
      <div
        className="w-[720px] max-w-full overflow-hidden rounded-[4px] border border-line bg-panel"
        onClick={(event) => event.stopPropagation()}
      >
        <header className="flex items-center gap-2 border-b border-line-soft px-4 py-2.5">
          <h2 className="text-[13px] font-semibold text-fg">实时行情演示</h2>
          <Badge tone={!enabled ? "default" : stream.status === "live" ? "ok" : "warn"}>
            {statusText}
          </Badge>
          <Button size="sm" variant="ghost" className="ml-auto" onClick={onClose}>
            关闭
          </Button>
        </header>

        <div className="space-y-3 p-4">
          <div className="flex flex-wrap items-center gap-1">
            {DEMO_SCOPES.map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => setScope(item.id)}
                className={
                  "rounded-full border px-2.5 py-0.5 text-[11px] transition-colors " +
                  (scope === item.id
                    ? "border-primary/50 bg-primary/10 text-primary"
                    : "border-line text-muted hover:text-fg")
                }
              >
                {item.name}
              </button>
            ))}
            <span className="ml-auto text-[11px] text-faint">只读推送，不触发额外采集</span>
          </div>

          {scope === "watchlist" && (
            entries.length === 0 ? (
              <p className="text-[12px] text-muted">
                自选为空。可以去「行情大屏」（高级）添加，或先用示例看通道是否通。
              </p>
            ) : (
              <div className="overflow-hidden rounded-[3px] border border-line-soft">
                <div className="flex items-center gap-2 border-b border-line-soft px-2.5 py-1.5 text-[11px] text-muted">
                  <span>
                    勾选要推送的自选（{selectedCodes.length}/{entries.length}）
                  </span>
                  <button
                    type="button"
                    className="ml-auto text-primary hover:underline"
                    onClick={() => setPicked(null)}
                  >
                    全选
                  </button>
                  <button
                    type="button"
                    className="text-muted hover:text-fg"
                    onClick={() => setPicked([])}
                  >
                    全不选
                  </button>
                </div>
                <div className="max-h-36 divide-y divide-line-soft/60 overflow-auto">
                  {entries.map((entry) => (
                    <label
                      key={entry.code}
                      className="flex items-center gap-2 px-2.5 py-1.5 text-[12px]"
                    >
                      <input
                        type="checkbox"
                        checked={selectedCodes.includes(entry.code)}
                        onChange={() => toggleCode(entry.code)}
                      />
                      <span className="font-mono text-muted">{entry.code}</span>
                      {entry.note && <span className="truncate text-faint">{entry.note}</span>}
                    </label>
                  ))}
                </div>
              </div>
            )
          )}

          {scope === "board" && (
            <div className="space-y-2">
              <div className="flex flex-wrap items-center gap-1">
                {BOARD_CATEGORIES.map((item) => (
                  <button
                    key={item}
                    type="button"
                    onClick={() => {
                      setBoardCategory(item);
                      setBoardCode(null);
                      setBoardPicked(null);
                    }}
                    className={
                      "rounded-full border px-2.5 py-0.5 text-[11px] transition-colors " +
                      (boardCategory === item
                        ? "border-primary/50 bg-primary/10 text-primary"
                        : "border-line text-muted hover:text-fg")
                    }
                  >
                    {item}
                  </button>
                ))}
                <Input
                  value={boardKeyword}
                  onChange={(event) => setBoardKeyword(event.target.value)}
                  placeholder="搜索板块名称或代码"
                  aria-label="搜索板块"
                  className="ml-auto h-7 w-44 text-[11.5px]"
                />
              </div>

              <div className="max-h-32 overflow-auto rounded-[3px] border border-line-soft">
                {boardsQuery.isLoading ? (
                  <p className="px-2.5 py-3 text-[12px] text-muted">正在读取板块…</p>
                ) : boardsQuery.isError ? (
                  <p className="px-2.5 py-3 text-[12px] text-up">{String(boardsQuery.error)}</p>
                ) : (boardsQuery.data?.items.length ?? 0) === 0 ? (
                  <p className="px-2.5 py-3 text-[12px] text-muted">没有匹配的板块。</p>
                ) : (
                  <div className="divide-y divide-line-soft/60">
                    {boardsQuery.data?.items.map((item) => (
                      <button
                        key={item.code}
                        type="button"
                        onClick={() => {
                          setBoardCode(item.code);
                          setBoardPicked(null);
                        }}
                        className={
                          "flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-[12px] transition-colors " +
                          (boardCode === item.code
                            ? "bg-primary/10 text-primary"
                            : "text-fg hover:bg-raised")
                        }
                      >
                        <span className="truncate">{item.name}</span>
                        <span className="ml-auto font-mono text-[11px] text-faint">
                          {item.code}
                        </span>
                      </button>
                    ))}
                  </div>
                )}
              </div>

              {boardCode && (
                <div className="overflow-hidden rounded-[3px] border border-line-soft">
                  <div className="flex items-center gap-2 border-b border-line-soft px-2.5 py-1.5 text-[11px] text-muted">
                    <span>
                      勾选要推送的成分股（{boardSelectedCodes.length}/{memberCodes.length}）
                    </span>
                    <button
                      type="button"
                      className="ml-auto text-primary hover:underline"
                      onClick={() => setBoardPicked(null)}
                    >
                      全选
                    </button>
                    <button
                      type="button"
                      className="text-muted hover:text-fg"
                      onClick={() => setBoardPicked([])}
                    >
                      全不选
                    </button>
                  </div>
                  {membersQuery.isLoading ? (
                    <p className="px-2.5 py-3 text-[12px] text-muted">正在读取成分股…</p>
                  ) : membersQuery.isError ? (
                    <p className="px-2.5 py-3 text-[12px] text-up">
                      {String(membersQuery.error)}
                    </p>
                  ) : memberCodes.length === 0 ? (
                    <p className="px-2.5 py-3 text-[12px] text-muted">该板块没有成分股。</p>
                  ) : (
                    <div className="max-h-36 divide-y divide-line-soft/60 overflow-auto">
                      {memberCodes.map((code) => (
                        <label
                          key={code}
                          className="flex items-center gap-2 px-2.5 py-1.5 text-[12px]"
                        >
                          <input
                            type="checkbox"
                            checked={boardSelectedCodes.includes(code)}
                            onChange={() => toggleBoardCode(code)}
                          />
                          <span className="font-mono text-muted">{code}</span>
                        </label>
                      ))}
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          <div className="overflow-hidden rounded-[3px] border border-line-soft">
            <div className="grid grid-cols-[110px_1fr_90px_86px] bg-raised px-3 py-1.5 text-[10.5px] text-faint">
              <span>代码</span>
              <span>现价</span>
              <span className="text-right">涨跌幅</span>
              <span className="text-right">时间</span>
            </div>
            <div className="divide-y divide-line-soft/60">
              {codes.map((code) => {
                const quote = stream.quotes[code];
                const pct =
                  quote && quote.last_close_price > 0
                    ? ((quote.last_price - quote.last_close_price) / quote.last_close_price) * 100
                    : null;
                return (
                  <div
                    key={code}
                    className="grid grid-cols-[110px_1fr_90px_86px] items-center px-3 py-1.5 font-mono text-[12px]"
                  >
                    <span className="text-muted">{code}</span>
                    <span className="text-fg">{quote ? quote.last_price.toFixed(2) : "—"}</span>
                    <span
                      className={
                        "text-right " +
                        (pct === null ? "text-faint" : pct >= 0 ? "text-up" : "text-down")
                      }
                    >
                      {pct === null ? "—" : `${pct >= 0 ? "+" : ""}${pct.toFixed(2)}%`}
                    </span>
                    <span className="text-right text-faint">
                      {quote ? clockOf(quote.update_time_raw) : "—"}
                    </span>
                  </div>
                );
              })}
              {codes.length === 0 && (
                <p className="px-3 py-6 text-center text-[12px] text-muted">没有可订阅的代码。</p>
              )}
            </div>
          </div>

          {stream.error && <p className="text-[11.5px] text-up">{stream.error}</p>}
          {truncated && <p className="text-[11px] text-faint">{truncatedReason}</p>}

          <div>
            <div className="flex items-baseline justify-between text-[11px] text-muted">
              <span>
                已用 {used} / {capacity || "—"}
              </span>
              <span className="text-faint">{percent}%</span>
            </div>
            <div className="mt-1 h-1.5 overflow-hidden rounded-full bg-raised">
              <div className="h-full bg-primary" style={{ width: `${percent}%` }} />
            </div>
          </div>

          <div className="flex items-center gap-2">
            <span className="shrink-0 text-[11px] text-faint">开发者接入：</span>
            <div className="min-w-0 flex-1">
              <Address value={url} enabled={enabled} />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
