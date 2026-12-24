import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { LayerSplit } from "./layer-split";

afterEach(() => cleanup());

describe("LayerSplit", () => {
  it("visually separates deterministic rules from optional explanations", () => {
    const { container, rerender } = render(
      <LayerSplit layer="rule" title="规则输出">
        <p>硬门通过</p>
      </LayerSplit>,
    );
    const rule = container.querySelector('[data-layer="rule"]');
    expect(rule).toBeTruthy();
    expect(rule?.className).toContain("border-primary");
    expect(screen.getByText("P0 规则层")).toBeTruthy();
    expect(screen.getByText("硬门通过")).toBeTruthy();

    rerender(
      <LayerSplit layer="explanation" title="研判" provider="LLM 可选">
        <p>模型解释</p>
      </LayerSplit>,
    );
    const explanation = container.querySelector('[data-layer="explanation"]');
    expect(explanation).toBeTruthy();
    expect(explanation?.className).toContain("border-dashed");
    expect(screen.getByText("P1 解释层")).toBeTruthy();
    expect(screen.getByText("LLM 可选")).toBeTruthy();
  });
});
