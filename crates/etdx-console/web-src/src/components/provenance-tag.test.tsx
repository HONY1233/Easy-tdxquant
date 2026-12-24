import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { ProvenanceTag, provenanceLabel } from "./provenance-tag";

afterEach(() => cleanup());

describe("ProvenanceTag", () => {
  it("maps source codes to readable labels without leaking raw protocol ids", () => {
    expect(provenanceLabel("7709")).toBe("行情网关 7709");
    expect(provenanceLabel("7615")).toBe("资讯网关 7615");
    expect(provenanceLabel("em")).toBe("东方财富");
    expect(provenanceLabel("kph")).toBe("开盘啦");
    expect(provenanceLabel("cninfo.announcement:1")).toBe("巨潮资讯");
    expect(provenanceLabel("local")).toBe("本地库");
    expect(provenanceLabel("unknown-source")).toBe("unknown-source");
  });

  it("shows source, time, stale and raw_only badges with expandable diagnostics", () => {
    const { container } = render(
      <ProvenanceTag
        source="em"
        fetchedAt="2026-04-02T02:00:00.000Z"
        stale
        rawOnly
        detail={<p>原始行 3 条</p>}
      />,
    );
    expect(screen.getByText("东方财富")).toBeTruthy();
    expect(screen.getByText("2026-04-02 02:00")).toBeTruthy();
    expect(screen.getByText("较旧")).toBeTruthy();
    expect(screen.getByText("raw_only")).toBeTruthy();
    expect(screen.getByText("原始行 3 条")).toBeTruthy();

    const details = container.querySelector("details") as HTMLDetailsElement;
    fireEvent.click(details.querySelector("summary") as HTMLElement);
    expect(details.open).toBe(true);
    expect(screen.getByText("原始来源：")).toBeTruthy();
    expect(screen.getAllByText("em").length).toBeGreaterThan(0);
  });
});
