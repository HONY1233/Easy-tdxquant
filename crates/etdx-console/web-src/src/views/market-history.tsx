// 市场雷达：历史复盘与盘口异动面板。
import { useState } from "react";
import { Panel, EmptyState, ErrorLine } from "@/components/panel";
import { Badge, Skeleton } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input, Select } from "@/components/ui/input";
import { cn } from "@/components/ui/utils";
import {
  shanghaiDate,
  useMarketEmChangeDetail,
  useMarketEmChanges,
  useMarketKphLimitHistory,
  useMarketKphLimitLadder,
  useMarketKphLimitResumption,
  useMarketKphMarketReview,
} from "@/api/market";
import {
  amount,
  changeTone,
  clockText,
  fixed2,
  formatSeconds,
  percent,
  plainValue,
  scalarText,
} from "./market-shared";

type ReviewSection = "history" | "ladder" | "review" | "resumption";

export function ReviewTab() {
  const [date, setDate] = useState(() => shanghaiDate(-1));
  const [section, setSection] = useState<ReviewSection>("history");
  const [kind, setKind] = useState("limit_up");
  const [limit, setLimit] = useState(50);
  const history = useMarketKphLimitHistory(date, kind, limit, section === "history");
  const ladder = useMarketKphLimitLadder(date, section === "ladder");
  const review = useMarketKphMarketReview(date, 30, 1, section === "review");
  const resumption = useMarketKphLimitResumption(date, 100, 1, section === "resumption");

  return (
    <div className="space-y-4">
      <Panel
        title="开盘啦历史复盘"
        hint="历史接口仅支持上海昨日及更早；共用市场雷达限流器，按需加载当前视图"
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Input
              type="date"
              aria-label="历史复盘日期"
              value={date}
              className="h-7 w-[132px] font-mono text-[12px]"
              onChange={(event) => setDate(event.target.value)}
            />
            <Select
              aria-label="历史复盘视图"
              value={section}
              className="h-7 text-[12px]"
              onChange={(event) => setSection(event.target.value as ReviewSection)}
            >
              <option value="history">涨跌停/风标池</option>
              <option value="ladder">涨停梯队</option>
              <option value="review">盘面梳理</option>
              <option value="resumption">涨停复盘</option>
            </Select>
            {section === "history" && (
              <>
                <Select
                  aria-label="历史涨跌停类型"
                  value={kind}
                  className="h-7 text-[12px]"
                  onChange={(event) => setKind(event.target.value)}
                >
                  <option value="limit_up">涨停</option>
                  <option value="limit_down">跌停</option>
                  <option value="wind_vane">风标</option>
                </Select>
                <Select
                  aria-label="历史涨跌停条数"
                  value={String(limit)}
                  className="h-7 text-[12px]"
                  onChange={(event) => setLimit(Number(event.target.value))}
                >
                  {[50, 100, 200, 500].map((value) => (
                    <option key={value} value={value}>
                      前 {value} 条
                    </option>
                  ))}
                </Select>
              </>
            )}
          </div>
        }
      >
        {section === "history" && (
          <>
            <ErrorLine error={history.isError ? history.error : null} />
            {history.isLoading && <Skeleton className="h-24 w-full" />}
            {history.data && history.data.items.length === 0 && (
              <EmptyState title="暂无历史涨跌停数据" />
            )}
            {history.data && history.data.items.length > 0 && (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[980px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                      <th className="py-1.5 pr-3 font-normal">代码</th>
                      <th className="py-1.5 pr-3 font-normal">名称</th>
                      <th className="py-1.5 pr-3 font-normal">封板时间</th>
                      <th className="py-1.5 pr-3 font-normal">开板时间</th>
                      <th className="py-1.5 pr-3 font-normal">封单额</th>
                      <th className="py-1.5 pr-3 font-normal">连板/标签</th>
                      <th className="py-1.5 pr-3 font-normal">题材</th>
                      <th className="py-1.5 pr-3 font-normal">原因</th>
                      <th className="py-1.5 pr-3 font-normal">换手</th>
                      <th className="py-1.5 font-normal">流通市值</th>
                    </tr>
                  </thead>
                  <tbody>
                    {history.data.items.map((item, index) => (
                      <tr
                        key={`${scalarText(item.code)}-${index}`}
                        className="border-b border-line-soft/60 last:border-b-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.code)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{scalarText(item.name)}</td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {formatSeconds(item.limit_time)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {formatSeconds(item.open_time)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {amount(item.seal_amount)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {[item.limit_count, item.limit_tag]
                            .map((value) => scalarText(value))
                            .filter((value) => value !== "—")
                            .join(" / ") || "—"}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">{plainValue(item.themes)}</td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.reason)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.turnover_rate)}
                        </td>
                        <td className="py-1.5 font-mono text-muted">
                          {amount(item.market_cap)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            {history.data?.truncated && (
              <p className="mt-2 text-[11px] text-faint">结果已按条数截断。</p>
            )}
          </>
        )}

        {section === "ladder" && (
          <>
            <ErrorLine error={ladder.isError ? ladder.error : null} />
            {ladder.isLoading && <Skeleton className="h-24 w-full" />}
            {ladder.data && ladder.data.items.length === 0 && (
              <EmptyState title="暂无涨停梯队" />
            )}
            {ladder.data && ladder.data.items.length > 0 && (
              <div className="overflow-x-auto">
                <table className="w-full min-w-[900px] border-collapse text-[12px]">
                  <thead>
                    <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                      <th className="py-1.5 pr-3 font-normal">代码</th>
                      <th className="py-1.5 pr-3 font-normal">名称</th>
                      <th className="py-1.5 pr-3 font-normal">连板</th>
                      <th className="py-1.5 pr-3 font-normal">封板时间</th>
                      <th className="py-1.5 pr-3 font-normal">板块</th>
                      <th className="py-1.5 pr-3 font-normal">封单</th>
                      <th className="py-1.5 pr-3 font-normal">人气</th>
                      <th className="py-1.5 pr-3 font-normal">板块涨停数</th>
                      <th className="py-1.5 font-normal">换手</th>
                    </tr>
                  </thead>
                  <tbody>
                    {ladder.data.items.map((item, index) => (
                      <tr
                        key={`${scalarText(item.code)}-${index}`}
                        className="border-b border-line-soft/60 last:border-b-0"
                      >
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.code)}
                        </td>
                        <td className="py-1.5 pr-3 text-fg">{scalarText(item.name)}</td>
                        <td className="py-1.5 pr-3 font-mono text-fg">
                          {scalarText(item.continuous)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {formatSeconds(item.limit_time_seconds)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.sector_name)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.big_order_seal)}
                        </td>
                        <td className="py-1.5 pr-3 text-muted">
                          {scalarText(item.popularity)}
                        </td>
                        <td className="py-1.5 pr-3 font-mono text-muted">
                          {scalarText(item.sector_limit_up_count)}
                        </td>
                        <td className="py-1.5 font-mono text-muted">
                          {scalarText(item.turnover)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </>
        )}

        {section === "review" && (
          <>
            <ErrorLine error={review.isError ? review.error : null} />
            {review.isLoading && <Skeleton className="h-24 w-full" />}
            {review.data && review.data.items.length === 0 && (
              <EmptyState title="暂无盘面梳理" />
            )}
            {review.data && review.data.items.length > 0 && (
              <div className="space-y-2.5">
                {review.data.items.map((item, index) => (
                  <div
                    key={`${scalarText(item.time_min)}-${index}`}
                    className="border-b border-line-soft/60 pb-2.5 last:border-b-0 last:pb-0"
                  >
                    <div className="flex flex-wrap items-center gap-2 text-[12px]">
                      <span className="font-mono text-faint">
                        {scalarText(item.time_min)}
                      </span>
                      <Badge tone="run">{scalarText(item.tag_name)}</Badge>
                      <span className="text-fg">{scalarText(item.sector_name)}</span>
                      <span className="text-[11.5px] text-muted">
                        {scalarText(item.tag_shuxing)}
                      </span>
                    </div>
                    <p className="mt-1 text-[12px] text-muted">
                      {scalarText(item.detail)}
                    </p>
                    {item.stocks.length > 0 && (
                      <p className="mt-1 text-[11.5px] text-faint">
                        {item.stocks
                          .map((stock) => `${scalarText(stock.code)} ${scalarText(stock.name)}`)
                          .join(" · ")}
                      </p>
                    )}
                  </div>
                ))}
              </div>
            )}
          </>
        )}

        {section === "resumption" && (
          <>
            <ErrorLine error={resumption.isError ? resumption.error : null} />
            {resumption.isLoading && <Skeleton className="h-24 w-full" />}
            {resumption.data && (
              <div className="space-y-3">
                {Object.keys(resumption.data.nums).length > 0 && (
                  <div className="flex flex-wrap gap-x-3 gap-y-1 text-[11.5px] text-muted">
                    {Object.entries(resumption.data.nums).map(([key, value]) => (
                      <span key={key}>
                        {key} <span className="font-mono text-fg">{plainValue(value)}</span>
                      </span>
                    ))}
                  </div>
                )}
                {resumption.data.items.length === 0 && <EmptyState title="暂无涨停复盘" />}
                {resumption.data.items.map((group, index) => (
                  <div
                    key={`${scalarText(group.sector_code)}-${index}`}
                    className="border-b border-line-soft/60 pb-2.5 last:border-b-0 last:pb-0"
                  >
                    <p className="mb-1.5 text-[12px] text-fg">
                      {scalarText(group.sector_name)}
                    </p>
                    <div className="space-y-1">
                      {group.stocks.map((stock, stockIndex) => (
                        <div
                          key={`${scalarText(stock.code)}-${stockIndex}`}
                          className="flex flex-wrap items-center gap-2 text-[11.5px]"
                        >
                          <span className="font-mono text-muted">
                            {scalarText(stock.code)}
                          </span>
                          <span className="text-fg">{scalarText(stock.name)}</span>
                          <span className="text-muted">
                            {scalarText(stock.continuous_desc)}
                          </span>
                          <span className="text-faint">
                            {scalarText(stock.reason_tag)}
                          </span>
                          <span className="text-faint">
                            {scalarText(stock.reason_detail)}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </Panel>
    </div>
  );
}

const CHANGE_TYPES = [
  { value: "8201", label: "火箭发射" },
  { value: "8202", label: "快速反弹" },
  { value: "8203", label: "加速下跌" },
  { value: "8204", label: "高台跳水" },
  { value: "8193", label: "大笔买入" },
  { value: "8194", label: "大笔卖出" },
  { value: "8205", label: "封涨停板" },
  { value: "8206", label: "封跌停板" },
  { value: "8207", label: "打开跌停板" },
  { value: "8208", label: "打开涨停板" },
  { value: "64", label: "有大买盘" },
  { value: "128", label: "有大卖盘" },
  { value: "8209", label: "竞价上涨" },
  { value: "8210", label: "竞价下跌" },
  { value: "8211", label: "高开5日线" },
  { value: "8212", label: "低开5日线" },
  { value: "8213", label: "向上缺口" },
  { value: "8214", label: "向下缺口" },
  { value: "8215", label: "60日新高" },
  { value: "8216", label: "60日新低" },
  { value: "8217", label: "60日大幅上涨" },
  { value: "8218", label: "60日大幅下跌" },
] as const;

export function ChangesTab() {
  const [changeType, setChangeType] = useState("8201");
  const [filterSt, setFilterSt] = useState(true);
  const [limit, setLimit] = useState(200);
  const [selected, setSelected] = useState<{
    code: string;
    name: string;
    market: string;
  } | null>(null);
  const changes = useMarketEmChanges(changeType, filterSt, limit);
  const detail = useMarketEmChangeDetail(
    selected?.code ?? "",
    selected?.market ?? "",
    "",
    Boolean(selected),
  );

  return (
    <div className="space-y-4">
      <Panel
        title="东方财富盘口异动"
        hint={
          changes.data
            ? `来源：${changes.data.source} · ${changes.data.change_type_name}`
            : "东方财富"
        }
        actions={
          <div className="flex flex-wrap items-center gap-1.5">
            <Select
              aria-label="盘口异动类型"
              value={changeType}
              className="h-7 text-[12px]"
              onChange={(event) => {
                setChangeType(event.target.value);
                setSelected(null);
              }}
            >
              {CHANGE_TYPES.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.value} {item.label}
                </option>
              ))}
            </Select>
            <Select
              aria-label="盘口异动过滤ST"
              value={filterSt ? "true" : "false"}
              className="h-7 text-[12px]"
              onChange={(event) => setFilterSt(event.target.value === "true")}
            >
              <option value="true">过滤 ST/北交</option>
              <option value="false">不过滤</option>
            </Select>
            <Select
              aria-label="盘口异动条数"
              value={String(limit)}
              className="h-7 text-[12px]"
              onChange={(event) => setLimit(Number(event.target.value))}
            >
              {[50, 200, 500, 2000].map((value) => (
                <option key={value} value={value}>
                  前 {value} 条
                </option>
              ))}
            </Select>
          </div>
        }
      >
        <ErrorLine error={changes.isError ? changes.error : null} />
        {changes.isLoading && <Skeleton className="h-24 w-full" />}
        {changes.data && changes.data.items.length === 0 && (
          <EmptyState title="暂无盘口异动" hint="非交易时段或该类型暂无触发。" />
        )}
        {changes.data && changes.data.items.length > 0 && (
          <div className="overflow-x-auto">
            <table className="w-full min-w-[640px] border-collapse text-[12px]">
              <thead>
                <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                  <th className="py-1.5 pr-3 font-normal">时间</th>
                  <th className="py-1.5 pr-3 font-normal">代码</th>
                  <th className="py-1.5 pr-3 font-normal">名称</th>
                  <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                  <th className="py-1.5 pr-3 font-normal">异动</th>
                  <th className="py-1.5 font-normal">详情</th>
                </tr>
              </thead>
              <tbody>
                {changes.data.items.map((item, index) => (
                  <tr
                    key={`${item.stock_code}-${item.time}-${index}`}
                    className="border-b border-line-soft/60 last:border-b-0"
                  >
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {clockText(item.time)}
                    </td>
                    <td className="py-1.5 pr-3 font-mono text-muted">
                      {item.stock_code}
                    </td>
                    <td className="py-1.5 pr-3 text-fg">{item.stock_name}</td>
                    <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                      {percent(item.change_pct)}
                    </td>
                    <td className="py-1.5 pr-3 text-muted">{item.change_type_name}</td>
                    <td className="py-1.5">
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() =>
                          setSelected({
                            code: item.stock_code,
                            name: item.stock_name,
                            market: scalarText(item.market),
                          })
                        }
                      >
                        查看
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {changes.data?.truncated && (
          <p className="mt-2 text-[11px] text-faint">结果已按条数截断。</p>
        )}
      </Panel>

      {selected && (
        <Panel
          title={`${selected.name} · 异动详情`}
          hint={`代码 ${selected.code} · 市场 ${selected.market}`}
        >
          <ErrorLine error={detail.isError ? detail.error : null} />
          {detail.isLoading && <Skeleton className="h-20 w-full" />}
          {detail.data && detail.data.items.length === 0 && (
            <EmptyState title="暂无当日异动详情" />
          )}
          {detail.data && detail.data.items.length > 0 && (
            <div className="overflow-x-auto">
              <table className="w-full min-w-[480px] border-collapse text-[12px]">
                <thead>
                  <tr className="border-b border-line-soft text-left text-[11px] text-faint">
                    <th className="py-1.5 pr-3 font-normal">时间</th>
                    <th className="py-1.5 pr-3 font-normal">类型</th>
                    <th className="py-1.5 pr-3 font-normal">价格</th>
                    <th className="py-1.5 pr-3 font-normal">涨跌幅</th>
                    <th className="py-1.5 font-normal">成交量</th>
                  </tr>
                </thead>
                <tbody>
                  {detail.data.items.map((item, index) => (
                    <tr
                      key={`${scalarText(item.time)}-${index}`}
                      className="border-b border-line-soft/60 last:border-b-0"
                    >
                      <td className="py-1.5 pr-3 font-mono text-muted">
                        {clockText(item.time)}
                      </td>
                      <td className="py-1.5 pr-3 text-fg">{item.type_name}</td>
                      <td className="py-1.5 pr-3 font-mono text-fg">{fixed2(item.price)}</td>
                      <td className={cn("py-1.5 pr-3 font-mono", changeTone(item.change_pct))}>
                        {percent(item.change_pct)}
                      </td>
                      <td className="py-1.5 font-mono text-muted">
                        {scalarText(item.volume)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Panel>
      )}
    </div>
  );
}
