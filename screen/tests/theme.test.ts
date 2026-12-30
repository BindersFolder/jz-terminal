import { afterEach, describe, expect, it } from "vitest";
import { applyTone, setTone, tone, toneChartBg, tonePanel, tonePicker } from "../src/theme";

afterEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset.tone;
  document.body.replaceChildren();
});

describe("color tones", () => {
  it("defaults to black and maps all four tones cleanly", () => {
    expect(tone()).toBe("black");
    expect(toneChartBg()).toBe("#000000");

    applyTone();
    expect(document.documentElement.dataset.tone).toBe("black");

    setTone("blue");
    expect(tone()).toBe("blue");
    expect(document.documentElement.dataset.tone).toBe("blue");
    expect(localStorage.getItem("jz.tone")).toBe("blue");
    expect(toneChartBg()).toBe("#131722");

    setTone("gray");
    expect(tone()).toBe("gray");
    expect(toneChartBg()).toBe("#181a1f");

    setTone("forest");
    expect(tone()).toBe("forest");
    expect(toneChartBg()).toBe("#0b1411");
  });

  it("renders tonePicker and tonePanel and syncs selections across both", () => {
    const picker = tonePicker();
    const panel = tonePanel();
    document.body.append(picker, panel);

    const pickDots = [...picker.querySelectorAll("button.tone-dot")];
    const panelBtns = [...panel.querySelectorAll("button")];
    expect(pickDots).toHaveLength(4);
    expect(panelBtns).toHaveLength(4);
    expect(picker.querySelector('[aria-pressed="true"]')?.getAttribute("data-tone")).toBe("black");
    expect(panel.querySelector('[aria-pressed="true"]')?.getAttribute("data-tone")).toBe("black");

    (picker.querySelector('button[data-tone="blue"]') as HTMLButtonElement).click();
    expect(tone()).toBe("blue");
    expect(picker.querySelector('[aria-pressed="true"]')?.getAttribute("data-tone")).toBe("blue");
    expect(panel.querySelector('[aria-pressed="true"]')?.getAttribute("data-tone")).toBe("blue");

    (panel.querySelector('button[data-tone="forest"]') as HTMLButtonElement).click();
    expect(tone()).toBe("forest");
    expect(picker.querySelector('[aria-pressed="true"]')?.getAttribute("data-tone")).toBe("forest");
    expect(panel.querySelector('[aria-pressed="true"]')?.getAttribute("data-tone")).toBe("forest");
  });
});
