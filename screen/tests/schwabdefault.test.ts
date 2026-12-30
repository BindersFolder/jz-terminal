import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, SAFE, bars, reset, server } from "./schwabstub";
import { chartView } from "../src/chart";
import { chartPanel } from "../src/pages/workspace";
import { singlePanel } from "../src/pages/single";
import { setBusFactory } from "../src/windows";
import { pickIn } from "./chartpick";
// These charts open on hours, which some sources have to make; what a chart opens on by itself is in chartopens.test.ts.
vi.mock("../src/chartdata", async (real) => ({ ...(await real<typeof import("../src/chartdata")>()), START_VIEW: { range: "1D", size: "1h" } }));

afterEach(() => {
  reset();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

function mountWith(opts: Parameters<typeof chartView>[0]) {
  const v = chartView(opts);
  const host = document.createElement("div");
  host.append(v.menus, v.el);
  document.body.append(host);
  return { v, host };
}

const label = (host: Element) => host.querySelector(".cv-src-name")?.textContent;

async function pickIbkr(host: Element) {
  pickIn(host, "source", "IBKR");
  await settle();
}

describe("a chart opens on SCHWAB while Schwab is signed in", () => {
  it("respects a persisted IBKR pick while clean storage opens on SCHWAB when signed in", async () => {
    const calls = server();
    localStorage.setItem("chart.source", JSON.stringify("ibkr"));
    const kept = mountWith({ schwab: SAFE });
    await kept.v.show("SCHX");
    expect(kept.v.source()).toBe("ibkr");
    expect(label(kept.host)).toBe("IBKR");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=30m&span=5%20D"]);
    expect(localStorage.getItem("chart.source")).toBe(JSON.stringify("ibkr"));
    kept.v.dispose();

    calls.length = 0;
    localStorage.clear();
    const clean = mountWith({ schwab: SAFE });
    await clean.v.show("SCHX");
    expect(clean.v.source()).toBe("schwab");
    expect(label(clean.host)).toBe("Schwab");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=1d&span=1%20M&source=schwab"]);
    clean.v.dispose();
  });

  it("with an address that says IBKR (a reload, a pop-out, the Mac app's window): SCHWAB, and IBKR's range is not put on Schwab", async () => {
    const calls = server();
    const { v } = mountWith({ schwab: PROBED, state: { source: "ibkr", range: "5D", size: "5m" } });
    await v.show("SCHX");
    expect(v.source()).toBe("schwab");
    expect(bars(calls)).toEqual(["GET /api/market/bars?symbol=SCHX&size=5m&span=5%20D&source=schwab"]);
    expect(v.state()).toMatchObject({ range: "1D", size: "1h" });
    v.dispose();
  });

  it("a pick of IBKR lasts through a redraw, symbol change, and reload; clearing returns to SCHWAB", async () => {
    const calls = server();
    const { v, host } = mountWith({ schwab: SAFE });
    await v.show("SCHX");
    await pickIbkr(host);
    expect(v.source()).toBe("ibkr");
    expect(bars(calls).at(-1)).toBe("GET /api/market/bars?symbol=SCHX&size=30m&span=5%20D");
    await v.show("SCHX");
    expect(v.source()).toBe("ibkr");
    await v.show("SCHB");
    expect(v.source()).toBe("ibkr");
    expect(bars(calls).at(-1)).toBe("GET /api/market/bars?symbol=SCHB&size=30m&span=5%20D");
    const state = v.state();
    v.dispose();
    const again = mountWith({ schwab: SAFE, state });
    await again.v.show("SCHB");
    expect(again.v.source()).toBe("ibkr");
    again.v.dispose();
    localStorage.removeItem("chart.source");
    const reset = mountWith({ schwab: SAFE, state });
    await reset.v.show("SCHB");
    expect(reset.v.source()).toBe("schwab");
    reset.v.dispose();
  });

  it("where the order goes never moves the chart: the chart beside the order box opens on SCHWAB with Interactive Brokers or Schwab last picked", async () => {
    for (const at of ["ibkr", "schwab"]) {
      server({ status: () => SAFE });
      localStorage.setItem("desk.orderAt", at);
      const panel = await chartPanel({ symbol: "SCHX", state: {}, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
      document.body.append(panel.el);
      await panel.show("SCHX");
      await settle();
      expect(panel.state().source).toBe("schwab");
      expect(label(panel.el)).toBe("Schwab");
      panel.stop();
      reset();
    }
  });

  it("a pop-out chart window whose address says IBKR opens on SCHWAB", async () => {
    server({ status: () => SAFE });
    setBusFactory(() => ({ post() {}, on: () => () => {} }));
    history.replaceState(null, "", "/w/chart?symbol=SCHX&src=ibkr&range=1D&size=1m");
    const root = document.createElement("div");
    document.body.append(root);
    await singlePanel(root, "chart", document.createElement("div"));
    await settle();
    expect(label(root)).toBe("Schwab");
    expect(new URLSearchParams(location.search).get("src")).toBeNull();
    pickIn(root, "source", "IBKR");
    await settle();
    expect(label(root)).toBe("IBKR");
    expect(location.search).not.toContain("src=");
    root.remove();
  });
});
