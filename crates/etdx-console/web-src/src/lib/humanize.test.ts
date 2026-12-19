import { describe, expect, it } from "vitest";
import { humanizeError } from "./humanize";

describe("humanizeError", () => {
  it("maps common failures to plain Chinese and keeps the raw text", () => {
    expect(humanizeError("Request timed out after 30s").summary).toContain("超时");
    expect(humanizeError("connection refused").summary).toContain("连不上");
    expect(humanizeError("HTTP 429 too many requests").summary).toContain("限流");
    expect(humanizeError("HTTP 403 forbidden").summary).toContain("拒绝访问");
    expect(humanizeError("os error: disk full").summary).toContain("磁盘");
    expect(humanizeError("decode failed: bad frame").summary).toContain("格式");
    expect(humanizeError("run cancelled by user").summary).toContain("取消");
  });

  it("never drops the original error and handles empty input", () => {
    const raw = "RpcError: something odd\nstack line 2";
    const result = humanizeError(raw);
    expect(result.raw).toBe(raw);
    expect(result.summary).toContain("采集失败");

    expect(humanizeError(null)).toEqual({ summary: "没有记录到错误详情", raw: "" });
    expect(humanizeError("   ").summary).toBe("没有记录到错误详情");
  });
});
