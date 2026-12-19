// fetch 封装：错误归一化。控制台无登录体系（只监听本机回环），401 不再特殊处理。
// 所有端点都走这里，保证行为一致。

export class ApiError extends Error {
  constructor(
    message: string,
    readonly status: number,
    readonly hint?: string,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

export class OfflineError extends Error {
  constructor() {
    super("控制台服务没有响应");
    this.name = "OfflineError";
  }
}

async function request<T>(path: string, options: RequestInit = {}): Promise<T> {
  let response: Response;
  try {
    response = await fetch(path, { credentials: "same-origin", ...options });
  } catch {
    throw new OfflineError();
  }
  const text = await response.text();
  const body: unknown = text ? JSON.parse(text) : null;
  if (!response.ok) {
    throw new ApiError(
      extractErrorMessage(body) || response.statusText,
      response.status,
      extractHint(body),
    );
  }
  return body as T;
}

function errorField(body: unknown, field: string): string {
  if (body === null || typeof body !== "object" || !("error" in body)) return "";
  const error = (body as { error: unknown }).error;
  if (typeof error === "string") return field === "message" ? error : "";
  if (error && typeof error === "object" && field in error) {
    return String((error as Record<string, unknown>)[field] ?? "");
  }
  return "";
}

function extractErrorMessage(body: unknown): string {
  return errorField(body, "message");
}

/** 后端给的下一步建议；没有就算了，前端不猜。 */
function extractHint(body: unknown): string | undefined {
  const hint = errorField(body, "hint");
  return hint || undefined;
}

export function get<T>(path: string): Promise<T> {
  return request<T>(path);
}

export function post<T>(path: string, body?: unknown): Promise<T> {
  return request<T>(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
}

export function put<T>(path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method: "PUT",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

export function del<T>(path: string): Promise<T> {
  return request<T>(path, { method: "DELETE" });
}
