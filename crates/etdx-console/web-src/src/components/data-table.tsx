import { cn } from "@/components/ui/utils";
import { Skeleton } from "@/components/ui/badge";
import { formatBytes, formatCn, formatCount, formatDateTime, formatDuration, changeColor } from "@/lib/format";
import type { ColumnDef } from "@/lib/datasets";

// 列模型驱动的结果表：datasets.ts 定义列，这里只管渲染。
// 后端加字段 → 注册表加一行 → 表格自动出现，不用改拼接逻辑。

function renderCell(row: Record<string, unknown>, column: ColumnDef) {
  const raw = row[column.key];
  if (raw === null || raw === undefined || raw === "") {
    return <span className="text-faint">—</span>;
  }
  if (column.render === "link") {
    const text = String(raw);
    return (
      <a
        href={text}
        target="_blank"
        rel="noreferrer"
        className="text-primary underline decoration-primary-dim underline-offset-2 hover:decoration-primary"
        title={text}
      >
        {text.length > 46 ? `${text.slice(0, 45)}…` : text}
      </a>
    );
  }
  if (column.render === "pill-buy-sell") {
    const side = String(raw).toLowerCase();
    const buy = side === "b" || side === "buy" || side === "1";
    return (
      <span
        className={cn(
          "inline-flex min-w-7 justify-center rounded-[3px] border px-1.5 text-[11px] leading-[18px]",
          buy ? "border-up/40 text-up" : "border-down/40 text-down",
        )}
      >
        {buy ? "买" : "卖"}
      </span>
    );
  }
  if (column.render === "datetime") {
    return <span className="font-mono text-[11.5px] text-muted">{formatDateTime(String(raw))}</span>;
  }
  if (typeof raw === "number" || column.format) {
    const value = typeof raw === "number" ? raw : Number(raw);
    if (Number.isNaN(value)) return <span className="text-faint">{String(raw)}</span>;
    const text =
      column.format === "bytes"
        ? formatBytes(value)
        : column.format === "cn"
          ? formatCn(value)
          : column.format === "duration"
            ? formatDuration(value)
            : formatCount(value);
    const tone = column.colorVs ? changeColor(value, Number(row[column.colorVs])) : null;
    return (
      <span
        className={cn(
          "font-mono tabular-nums",
          tone === "up" && "text-up",
          tone === "down" && "text-down",
        )}
      >
        {text}
      </span>
    );
  }
  const text = String(raw);
  return <span title={text}>{text.length > 60 ? `${text.slice(0, 59)}…` : text}</span>;
}

export function DataTable({
  columns,
  rows,
  loading,
  emptyTitle,
  emptyHint,
  rowKey,
  onRowClick,
  animate = true,
}: {
  columns: ColumnDef[];
  rows: Record<string, unknown>[];
  loading?: boolean;
  emptyTitle?: string;
  emptyHint?: string;
  rowKey?: (row: Record<string, unknown>, index: number) => string | number;
  onRowClick?: (row: Record<string, unknown>) => void;
  animate?: boolean;
}) {
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse text-[12.5px]">
        <thead>
          <tr className="border-b border-line">
            {columns.map((column) => (
              <th
                key={column.key}
                className={cn(
                  "px-2 py-1.5 text-[11px] font-medium whitespace-nowrap text-faint",
                  column.align === "right" ? "text-right" : "text-left",
                )}
              >
                {column.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {loading &&
            Array.from({ length: 8 }).map((_, index) => (
              <tr key={`skeleton-${index}`} className="border-b border-line-soft/60">
                {columns.map((column) => (
                  <td key={column.key} className="px-2 py-2">
                    <Skeleton className="h-3 w-full max-w-24" />
                  </td>
                ))}
              </tr>
            ))}
          {!loading &&
            rows.map((row, index) => (
              <tr
                key={rowKey ? rowKey(row, index) : index}
                onClick={onRowClick ? () => onRowClick(row) : undefined}
                className={cn(
                  "border-b border-line-soft/60 hover:bg-raised/60",
                  onRowClick && "cursor-pointer",
                  animate && index < 12 && "row-in",
                )}
                style={animate && index < 12 ? { animationDelay: `${index * 20}ms` } : undefined}
              >
                {columns.map((column) => (
                  <td
                    key={column.key}
                    className={cn(
                      "px-2 py-1.5 align-top",
                      column.align === "right" ? "text-right" : "text-left",
                    )}
                  >
                    {renderCell(row, column)}
                  </td>
                ))}
              </tr>
            ))}
        </tbody>
      </table>
      {!loading && rows.length === 0 && (
        <div className="py-8 text-center">
          <p className="text-[13px] text-muted">{emptyTitle ?? "没有匹配的数据"}</p>
          {emptyHint && <p className="mt-1 text-[11.5px] text-faint">{emptyHint}</p>}
        </div>
      )}
    </div>
  );
}
