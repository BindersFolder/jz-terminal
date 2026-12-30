import { afterEach, expect, it, vi } from "vitest";
vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
import { PROBED, reset, server } from "./schwabstub";
import { chartPanel } from "../src/pages/workspace";
import { INDS, TYPES } from "../src/chart";
import { RANGES } from "../src/chartdata";
import { QT_CATALOG } from "../src/qtcatalog";
import { JZ_DRAW_TOOLS } from "../src/qtdrawings";
import { menuBtn } from "./chartpick";

// A change to a page or its layout may move the chart's features, never lose one.

afterEach(reset);

const words = (el: ParentNode, sel: string) => [...el.querySelectorAll(sel)].map((b) => (b.textContent?.trim() || b.getAttribute("aria-label")) ?? "");

it("the chart keeps every control, tool, type and indicator", async () => {
  server({ status: () => PROBED });
  const c = await chartPanel({ symbol: "SPY", state: { source: "schwab" }, kindOf: () => "", onNews: () => {}, onState: () => {} } as any);
  document.body.append(c.el);
  await c.show("SPY");
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));

  const line = words(c.el, ".cv button, .cv a");
  for (const w of ["Compare", "Tester and tools", "Support lines", "Extended hours", "Session marks", "Volume", "Log scale", "Chart settings", "Picture", "Data file (CSV)", "Save", "Record", "News of SPY", "Option chain", "▲ BUY", "▼ SELL"]) expect(line, w).toContain(w);
  for (const w of ["Show 2 hours ▾", "Indicators ▾", "Draw ▾", "⋯", "Schwab"]) expect(line, w).toContain(w);
  menuBtn(c.el, "source").click();
  expect(words(c.el, ".cv-src-says [data-k]")).toEqual(["Schwab", "Alpaca", "Webull", "Moomoo", "IBKR"]);
  expect(words(c.el, ".cv-tf-q").sort()).toEqual(["1s", "5s", "15s", "30s", "1m", "5m", "15m", "1h", "4h", "1D", "1W"].sort());
  expect(c.el.querySelector(".cv-tf-in")).not.toBeNull();
  expect(words(c.el, ".cv-ranges button")).toEqual(["1D", "5D", "1M", "3M", "6M", "YTD", "1Y", "5Y", "10Y"]);
  expect(words(c.el, ".cv-jz-ranges button")).toEqual(["1H", "2H", "4H", "12H", "ALL"]);
  expect(c.el.querySelector(".cv-jz-custom")).not.toBeNull();
  expect(words(c.el, ".qt-dock-tabs button")).toEqual(["TESTER", "SEASONALS", "STOPS (24H)", "ALERTS", "EDITOR"]);
  expect(c.el.querySelectorAll(".draw-bar button").length).toBeGreaterThanOrEqual(JZ_DRAW_TOOLS.length + 5);

  expect(JZ_DRAW_TOOLS.map((t) => t.id)).toEqual(["cursor", "trend", "ray", "extended", "hline", "hray", "vline", "channel", "rect", "fib", "measure", "long", "short", "text"]);
  expect(TYPES.map(([k]) => k)).toEqual(["candles", "hollow", "volcandles", "bars", "highlow", "line", "linemarkers", "step", "area", "baseline", "columns", "heikin", "renko", "linebreak", "rangebars", "kagi", "pnf"]);
  expect(INDS.map(([k]) => k)).toEqual(["volume", "rvol", "vwap", "ema9", "ema20", "ema200", "ma20", "ma50", "ma200", "bb", "rsi", "macd", "sessions"]);
  expect(QT_CATALOG).toHaveLength(89);
  expect(RANGES).toHaveLength(9);
  c.stop();
});

it("the ⋯ list closes on what opens something, and stays for what is only turned on or off", async () => {
  server({ status: () => PROBED });
  const c = await chartPanel({ symbol: "SPY", state: { source: "schwab" }, kindOf: () => "", onNews: () => {}, onState: () => {} } as any);
  document.body.append(c.el);
  await c.show("SPY");
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));

  const more = c.el.querySelector<HTMLButtonElement>('[aria-label="Chart: more"]')!;
  const list = c.el.querySelector(".cv-more")!.closest<HTMLElement>(".cmenu-list")!;
  const pick = (name: string) => [...list.querySelectorAll("button")].find((b) => b.textContent!.trim() === name)!.click();
  more.click();
  pick("Log scale");
  expect(list.hidden).toBe(false);
  pick("Tester and tools");
  expect(list.hidden).toBe(true);
  expect(c.el.querySelector<HTMLElement>(".qt-dock")!.hidden).toBe(false);
  c.stop();
});
