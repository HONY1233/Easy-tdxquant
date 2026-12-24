import { afterEach, describe, expect, it } from "vitest";

import { stockCodeFromHash } from "./data";

afterEach(() => {
  window.location.hash = "";
});

describe("stock deep-link parsing", () => {
  it("accepts both #/stock?code= and legacy #/data?code= links", () => {
    window.location.hash = "#/stock?code=sh600519";
    expect(stockCodeFromHash()).toBe("sh600519");
    window.location.hash = "#/data?code=000001&from=telegraph";
    expect(stockCodeFromHash()).toBe("000001");
  });
});
