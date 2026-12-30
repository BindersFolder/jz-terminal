// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../src/chart", () => ({
  schwabStatus: async () => ({}),
  webullStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  moomooStatus: async () => ({ usable: false, configured: false, offers: [], words: "" }),
  alpacaStatus: async () => ({ usable: false, configured: false, feed: "iex", stream_connected: false, offers: [], words: "", src: "" }),
  chartView: () => ({ menus: document.createElement("span"), el: document.createElement("div"), show: async () => {}, dispose() {} }),
}));

type Scanner = typeof import("../src/pages/scanner");
let scanner: Scanner;

describe("a halt on the scanner's symbol card", () => {
  const ago = (s: number) => new Date(Date.now() - s * 1000).toISOString();
  const halt = (over: any = {}) => ({ symbol: "ABCD", state: "halted", halted_at: ago(120), resume_at: null, code: "LUDP", reason: "volatility pause", market: "NASDAQ", ...over });
  let halts: any = null;
  const reply = (rows: any[], over: any = {}) => (halts = { as_of: ago(30), stale: false, cut: false, problem: null, rows, ...over });
  const said = (root: ParentNode) => {
    const f = [...root.querySelectorAll(".f")].find((x) => x.querySelector(".k")?.textContent === "Halted")!;
    const line = root.querySelector<HTMLElement>(".halt-row")!;
    return [f.querySelector(".v")!.textContent, line.hidden ? "" : line.querySelector(".num")!.textContent];
  };
  let held: any = null;
  const quote = () => ({ on: true, symbol: "ABCD", in_table: !!held, row: held, headlines: [], news: { state: "found" }, halted: null, halts: { read: true, as_of: null, problem: null } });
  const page = async () => {
    const by: Record<string, () => unknown> = {
      "/api/halts": () => halts,
      "/api/scanner/alerts": () => ({ on: true, sound: false, newest_id: 1, kinds: [], alerts: [] }),
      "/api/scanner/quote": quote,
      "/api/scanner/checklist": () => ({ items: [], checked: [] }),
      "/api/scanner/hod": () => ({ alerts: [], scanners: {}, scanner_meta: [], jz_by_symbol: {} }),
    };
    vi.stubGlobal("fetch", async (path: string) => {
      const key = Object.keys(by).find((k) => path.startsWith(k));
      return new Response(JSON.stringify(key ? by[key]() : path.startsWith("/api/scanner?") || path === "/api/scanner" ? { on: true, rows: [], thresholds: {} } : {}), { status: 200 });
    });
    history.replaceState(null, "", "/scanner?symbol=ABCD");
    const root = document.createElement("div");
    document.body.append(root);
    await scanner.scannerPage(root);
    await vi.advanceTimersByTimeAsync(2000);
    return root;
  };
  beforeEach(async () => {
    vi.useFakeTimers({ now: new Date("2026-12-23T15:35:00Z") });
    vi.resetModules();
    scanner = await import("../src/pages/scanner");
  });
  afterEach(async () => {
    document.body.replaceChildren();
    await vi.advanceTimersByTimeAsync(scanner.REFRESH_MS + 1000);
    vi.useRealTimers();
    vi.unstubAllGlobals();
    localStorage.clear();
    history.replaceState(null, "", "/");
  });

  it.each([
    ["in the table", { symbol: "ABCD", price: 6.42, change_pct: 38.4, score: { shown: "5 / 5", group: "meets_all", checks: [] }, missing: [] }],
    ["not in the table", null],
  ])("%s: says Yes or No only with the time of a new list, and a known halt on an old one as not read since", async (_, row) => {
    held = row;
    reply([halt()]);
    const root = await page();
    expect(said(root)).toEqual(["Yes · list as of 10:34 AM", "HALTED 10:33:00 AM · volatility pause · no resume time yet · list as of 10:34 AM"]);
    reply([halt()], { stale: true, as_of: "2026-12-23T15:31:10Z" });
    await vi.advanceTimersByTimeAsync(6000);
    const [fact, line] = said(root);
    expect(fact).toBe("was halted, not read since 10:31 AM");
    expect(line).toMatch(/^Halts not read since 10:31 AM · was HALTED /);
    reply([], { stale: true, as_of: "2026-12-23T15:31:10Z" });
    await vi.advanceTimersByTimeAsync(6000);
    expect(said(root)).toEqual(["not read since 10:31 AM", ""]);
    reply([]);
    await vi.advanceTimersByTimeAsync(6000);
    expect(said(root)).toEqual(["No · list as of 10:34 AM", ""]);
    reply([halt({ halted_at: ago(300), resume_at: ago(60) })]);
    await vi.advanceTimersByTimeAsync(6000);
    expect(said(root)[0]).toMatch(/^No · list as of /);
    expect(said(root)[1]).toMatch(/^Trading resumed .*, per the list as of /);
  });

  it("a halt that comes while a button on the card has focus shows, and the button keeps its focus", async () => {
    held = null;
    reply([]);
    const root = await page();
    expect(said(root)[0]).toMatch(/^No · /);
    const chart = [...root.querySelectorAll<HTMLButtonElement>(".sc-quick-acts button")].find((b) => b.textContent === "Chart")!;
    chart.focus();
    expect(document.activeElement).toBe(chart);
    reply([halt()]);
    await vi.advanceTimersByTimeAsync(3 * scanner.REFRESH_MS);
    const [fact, line] = said(root);
    expect(fact).toMatch(/^Yes · list as of /);
    expect(line).toMatch(/^HALTED .* · volatility pause/);
    expect(root.querySelector(".halt-row .num")!.getAttribute("aria-label")).toContain("HALTED");
    expect(document.activeElement).toBe(chart);
    expect(chart.isConnected).toBe(true);
  });
});
