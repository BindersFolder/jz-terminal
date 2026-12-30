import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { SAFE, reset, server } from "./schwabstub";
import { chartPanel } from "../src/pages/workspace";
import { pickIn } from "./chartpick";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

afterEach(reset);

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function panelOn(status: unknown) {
  server({ status: () => status });
  const panel = await chartPanel({ symbol: "SCHX", state: {}, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
  document.body.append(panel.el);
  await panel.show("SCHX");
  await settle();
  const late = () => panel.el.querySelector("aside.obox .ob-late") as HTMLElement;
  return { panel, late };
}

describe("the order box's line about the chart's price", () => {
  it("beside IBKR's late bars: one line just above the price field", async () => {
    const { panel, late } = await panelOn({ ...SAFE, signed_in: false });
    expect(late().hidden).toBe(false);
    expect(late().textContent).toBe("The chart is about 15 minutes late: the live price may differ.");
    expect(late().nextElementSibling?.querySelector('input[name="limit_price"]')).not.toBeNull();
    (panel.el.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    expect((panel.el.querySelector("aside.obox") as HTMLElement).hidden).toBe(false);
    expect(late().hidden).toBe(false);
    panel.stop();
  });

  it("beside SCHWAB: no line; IBKR picked: the line; SCHWAB again: gone", async () => {
    const { panel, late } = await panelOn(SAFE);
    expect(panel.state().source).toBe("schwab");
    expect(late().hidden).toBe(true);
    pickIn(panel.el, "source", "IBKR");
    await settle();
    expect(late().hidden).toBe(false);
    expect(late().textContent).toBe("The chart is about 15 minutes late: the live price may differ.");
    ([...panel.el.querySelectorAll(".cv-src-line button")].find((b) => b.textContent === "SCHWAB") as HTMLButtonElement).click();
    await settle();
    expect(panel.state().source).toBe("schwab");
    expect(late().hidden).toBe(true);
    panel.stop();
  });
});
