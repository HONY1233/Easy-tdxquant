import { ApiError } from "@/lib/api-client";

/** 统一错误文案：保留后端给的 hint，不把 ApiError 降级成 "[object Object]"。 */
export function errorText(error: unknown): string {
  if (error instanceof ApiError) {
    return error.hint ? `${error.message}（${error.hint}）` : error.message;
  }
  if (error instanceof Error) return error.message;
  return String(error);
}
