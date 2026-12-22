import { HashRouter, Navigate, Route, Routes } from "react-router";
import { useEffect, useState } from "react";
import { useHealth } from "@/api/session";
import { useOverview } from "@/api/collect";
import { settingValue, useSettings, useUpdateSettings } from "@/api/settings";
import { useSecurity } from "@/api/security";
import { cn } from "@/components/ui/utils";
import { StatusDot, type PipelinePhase } from "@/components/status";
import { NoticeBar } from "@/components/toast";
import { OverviewView } from "@/views/overview";
import { CollectView } from "@/views/collect";
import { DataView } from "@/views/data";
import { DecisionView } from "@/views/decision";
import { MarketView } from "@/views/market";
import { TelegraphView } from "@/views/telegraph";
import { EgressView } from "@/views/egress";
import { McpView } from "@/views/mcp";
import { AuditView } from "@/views/audit";
import { QuotesView } from "@/views/quotes";
import { CatalogView } from "@/views/catalog";
import { OpsView } from "@/views/ops";
import { SettingsView } from "@/views/settings";
import { RpcConsole } from "@/views/rpc-console";
import { SqlConsole } from "@/views/sql-console";

// 五个常用页面是全部日常路径；其余都在"高级"里，默认收起。
const NAV = [
  { path: "/overview", label: "首页", code: "01" },
  { path: "/decision", label: "决策", code: "02" },
  { path: "/market", label: "市场雷达", code: "03" },
  { path: "/telegraph", label: "电报", code: "04" },
  { path: "/collect", label: "采集", code: "05" },
  { path: "/egress", label: "接出", code: "06" },
  { path: "/data", label: "我的数据", code: "07" },
  { path: "/settings", label: "设置", code: "08" },
];

const ADVANCED_NAV = [
  { path: "/quotes", label: "行情大屏", code: "09" },
  { path: "/mcp", label: "MCP", code: "10" },
  { path: "/ops", label: "运维与日志", code: "11" },
  { path: "/audit", label: "操作审计", code: "12" },
  { path: "/catalog", label: "接口目录", code: "13" },
  { path: "/rpc", label: "RPC 控制台", code: "14" },
  { path: "/sql", label: "SQL 查询", code: "15" },
];

// 控制台只监听本机回环，无登录体系；打开即用。
export function App() {
  const health = useHealth();
  const settings = useSettings();
  const updateSettings = useUpdateSettings();
  const [advancedOpen, setAdvancedOpen] = useState(false);

  // 首屏从设置里恢复展开状态；之后本地点一下立即生效并回写设置。
  const storedAdvanced = settingValue(settings.data, "ui.advanced_mode") === true;
  useEffect(() => {
    if (storedAdvanced) setAdvancedOpen(true);
  }, [storedAdvanced]);

  const toggleAdvanced = () => {
    const next = !advancedOpen;
    setAdvancedOpen(next);
    updateSettings.mutate({ "ui.advanced_mode": next });
  };

  if (health.isError) {
    return (
      <div className="grid min-h-screen place-items-center px-6">
        <div className="max-w-md rounded-[4px] border border-up/40 bg-panel p-5">
          <p className="text-[13px] text-fg">控制台服务没有响应，检查 etdx 进程是否在运行。</p>
          <p className="mt-1 text-xs text-muted">{String(health.error)}</p>
        </div>
      </div>
    );
  }

  return (
    <HashRouter>
      <div className="grid min-h-screen grid-cols-[184px_1fr] grid-rows-[38px_1fr] max-lg:grid-cols-1 max-lg:grid-rows-[38px_auto_1fr]">
        {/* 顶栏：布局即信息——管线心跳常驻，不占主区 */}
        <header className="col-span-2 flex items-center gap-4 border-b border-line-soft bg-panel px-5 text-xs text-muted max-lg:col-span-1">
          <span className="font-semibold text-fg">etdx 数据底座</span>
          <span className="font-mono text-[11px]">v{health.data?.version ?? "…"}</span>
          <span className="font-mono text-[11px] text-faint">
            {health.data ? `schema v${health.data.schema_version}` : ""}
          </span>
          <PipelineHeartbeat />
          <span className="ml-auto font-mono text-fg">
            <LiveClock />
          </span>
        </header>
        <Sidebar advanced={advancedOpen} onToggleAdvanced={toggleAdvanced} />
        <main className="min-w-0 px-5 py-4">
          <Routes>
            <Route path="/overview" element={<OverviewView />} />
            <Route path="/decision" element={<DecisionView />} />
            <Route path="/market" element={<MarketView />} />
            <Route path="/telegraph" element={<TelegraphView />} />
            <Route path="/collect" element={<CollectView />} />
            <Route path="/egress" element={<EgressView />} />
            <Route path="/data" element={<DataView />} />
            <Route path="/mcp" element={<McpView />} />
            <Route path="/audit" element={<AuditView />} />
            <Route path="/quotes" element={<QuotesView />} />
            <Route path="/catalog" element={<CatalogView />} />
            <Route path="/ops" element={<OpsView />} />
            <Route path="/settings" element={<SettingsView />} />
            {/* 高级页：单独路由，刷新/收藏都能直接落到具体工具。 */}
            <Route path="/rpc" element={<RpcConsole />} />
            <Route path="/sql" element={<SqlConsole />} />
            <Route path="*" element={<Navigate to="/overview" replace />} />
          </Routes>
        </main>
      </div>
      <NoticeBar />
    </HashRouter>
  );
}

function Sidebar({
  advanced,
  onToggleAdvanced,
}: {
  advanced: boolean;
  onToggleAdvanced: () => void;
}) {
  const [path, setPath] = useState(window.location.hash.slice(1) || "/overview");
  const security = useSecurity();
  useEffect(() => {
    const onHash = () => setPath(window.location.hash.slice(1) || "/overview");
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  const link = (item: { path: string; label: string; code: string }) => (
    <a
      key={item.path}
      href={`#${item.path}`}
      className={cn(
        "flex items-center gap-2.5 border-l-2 px-[18px] py-2 text-[13px]",
        path.startsWith(item.path)
          ? "border-primary bg-gradient-to-r from-primary/10 to-transparent text-fg"
          : "border-transparent text-muted hover:text-fg",
      )}
    >
      {item.label}
      <span
        className={cn(
          "ml-auto font-mono text-[11px]",
          path.startsWith(item.path) ? "text-primary" : "text-faint",
        )}
      >
        {item.code}
      </span>
    </a>
  );

  return (
    <nav className="border-r border-line-soft bg-panel py-3 max-lg:border-r-0 max-lg:border-b">
      {NAV.map(link)}
      {advanced && (
        <>
          <p className="mt-4 px-4 text-[10.5px] font-medium tracking-wide text-faint">高级</p>
          {ADVANCED_NAV.map(link)}
        </>
      )}
      <button
        type="button"
        onClick={onToggleAdvanced}
        className="mt-3 px-[18px] text-left text-[11px] text-faint hover:text-fg"
      >
        {advanced ? "隐藏高级页面" : "显示高级页面"}
      </button>
      <p className="mt-4 px-4 text-[10.5px] leading-relaxed text-faint">
        {security.data?.active_remote ? "已开放局域网访问" : "只监听 127.0.0.1"}
        <br />
        数据写入只走采集任务
      </p>
    </nav>
  );
}

// 心跳：运行中任务数 >0 → 脉冲；=0 → 静止；接口失败 → 红点。
function PipelineHeartbeat() {
  const overview = useOverview();
  const running = (overview.data?.runs ?? []).filter((run) => run.status === "running").length;
  const phase: PipelinePhase = overview.isError
    ? "failed"
    : running > 0
      ? "persisting"
      : overview.data
        ? "ok"
        : "idle";
  const label = overview.isError
    ? "调度器离线"
    : running > 0
      ? `${running} 个任务运行中`
      : "调度器就绪";
  return (
    <span className="inline-flex items-center gap-1.5">
      <StatusDot phase={phase} />
      <span className={running > 0 ? "text-primary" : undefined}>{label}</span>
    </span>
  );
}

function LiveClock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  }, []);
  return <>{now.toLocaleTimeString("zh-CN", { hour12: false })}</>;
}
