import { vi } from "vitest";
import { chartClock, chartView, type SchwabStatus } from "../src/chart";
import { st } from "./chartlibstub";

const OUTSIDE_QUIET = Date.UTC(2026, 11, 1, 16, 0);
export const pinClock = (ms: number) => {
  chartClock.now = () => ms;
  chartClock.mono = () => ms;
};
pinClock(OUTSIDE_QUIET);

export const TODAY = { day: "2026-12-01", trading: true, close: "16:00" };
export const SAFE: SchwabStatus = { signed_in: true, offers: [["1d", "1 M"]], ext: false, offers_src: "the safe set", safe: true, phase: "regular", session: TODAY };
export const PROBED: SchwabStatus = { ...SAFE, offers: [["1m", "1 D"], ["5m", "1 D"], ["10m", "1 D"], ["5m", "5 D"], ["30m", "1 M"], ["1d", "1 M"], ["1d", "1 Y"]], safe: false, offers_src: "logs/schwab/probe-2026-12-01.json" };

export function session(minutes: number, step: number, from = Date.UTC(2026, 11, 1, 9, 30) / 1000, off = 5) {
  const out: any[] = [];
  for (let k = 0; k * step < minutes * 60; k++) {
    const wall = from + k * step;
    out.push({ time: wall, utc: wall + off * 3600, open: 600, high: 601, low: 599, close: 600 + (k % 3) * 0.1, volume: 100 + k });
  }
  return out;
}

export function days(n: number) {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 10, 30); out.length < n; t -= 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.unshift({ time: d.toISOString().slice(0, 10), open: 600, high: 602, low: 598, close: 601, volume: 1000 });
  }
  return out;
}

export function server(opts: { quote?: () => any; bars?: (size: string, url: URL) => any; status?: () => any } = {}) {
  const calls: string[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    let body: any = { error: "no such endpoint" };
    let status = 404;
    const moved = chartClock.now() - OUTSIDE_QUIET;
    if (path.startsWith("/api/market/bars")) {
      const u = new URL(path, "http://x");
      const size = u.searchParams.get("size") ?? "1d";
      body = opts.bars?.(size, u) ?? { bars: size === "1d" ? days(22) : session(85, 300), src: `made-up ${size}`, read_at_utc: new Date(Date.UTC(2026, 11, 1, 15, 56) + moved).toISOString(), source: u.searchParams.get("source") ?? "ibkr" };
      status = 200;
    } else if (path.startsWith("/api/schwab/quote")) {
      body = opts.quote?.() ?? { symbol: "SPY", last: 600.5, regular_last: 600.5, trade_time: Date.UTC(2026, 11, 1, 15, 52), quote_time: Date.UTC(2026, 11, 1, 15, 52, 3) + moved, age_s: 1, realtime: true, phase: "regular", session: TODAY, src: "made-up quote" };
      status = 200;
    } else if (path.startsWith("/api/schwab/chart") && opts.status) {
      body = opts.status();
      status = 200;
    } else if (path.startsWith("/api/drawings?")) {
      body = { drawings: [], overlays: [], cap: 100, src: "table drawings" };
      status = 200;
    }
    return new Response(JSON.stringify(body), { status });
  });
  return calls;
}

/** Opens on a year of day bars unless told a view; what a chart opens on by itself is tested in chartstart.test.ts. */
export function mount(status?: SchwabStatus, view: { range: string; size: string } = { range: "1Y", size: "1D" }) {
  const v = chartView({ schwab: status, state: view as object });
  const host = document.createElement("div");
  host.append(v.menus, v.el);
  document.body.append(host);
  return { v, host };
}

export const chartNow = () => st.charts[st.charts.length - 1];
export const bars = (calls: string[]) => calls.filter((c) => c.includes("/api/market/bars"));
export const quotes = (calls: string[]) => calls.filter((c) => c.includes("/api/schwab/quote"));

export function reset() {
  pinClock(OUTSIDE_QUIET);
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  st.charts.length = 0;
  localStorage.clear();
  delete (document as any).hidden;
}

export const fakeTimers = () => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval"] });

/** What a chart says of its source: the mark in view, and all of it as a press on the mark shows it. */
export const sourceSays = (host: Element) => ({
  mark: host.querySelector(".cv-src-mark:not([hidden])")?.textContent ?? null,
  full: [...(host.querySelector(".cv-src-says")?.children ?? [])].filter((e) => !(e as HTMLElement).hidden).map((e) => e.textContent).join(" "),
});
