import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { chartPanel } from "../src/pages/workspace";
import { market } from "../src/pages/market";
import { halfHours } from "./chartlibstub";

type Rule = { media: string | null; sels: string[]; decls: [string, string][]; order: number };

function parse(css: string): Rule[] {
  const out: Rule[] = [];
  let order = 0;
  const walk = (text: string, media: string | null) => {
    let i = 0;
    while (i < text.length) {
      const open = text.indexOf("{", i);
      if (open < 0) break;
      const prelude = text.slice(i, open).trim();
      if (prelude.startsWith("@")) {
        let depth = 1;
        let j = open + 1;
        for (; j < text.length && depth > 0; j++) depth += text[j] === "{" ? 1 : text[j] === "}" ? -1 : 0;
        if (prelude.startsWith("@media")) walk(text.slice(open + 1, j - 1), prelude.slice(6).trim());
        i = j;
        continue;
      }
      const close = text.indexOf("}", open);
      const decls = text
        .slice(open + 1, close)
        .split(";")
        .map((d) => d.trim())
        .filter((d) => d.includes(":"))
        .map((d) => [d.slice(0, d.indexOf(":")).trim(), d.slice(d.indexOf(":") + 1).trim()] as [string, string]);
      out.push({ media, sels: prelude.split(",").map((s) => s.trim()), decls, order: order++ });
      i = close + 1;
    }
  };
  walk(css.replace(/\/\*[\s\S]*?\*\//g, ""), null);
  return out;
}

function applies(media: string | null, w: number): boolean {
  if (media === null) return true;
  if (/prefers|print|hover|orientation|pointer/.test(media)) return false;
  for (const m of media.matchAll(/min-width:\s*(\d+)px/g)) if (w < Number(m[1])) return false;
  for (const m of media.matchAll(/max-width:\s*(\d+)px/g)) if (w > Number(m[1])) return false;
  return true;
}

function specificity(sel: string): number {
  const ids = (sel.match(/#[\w-]+/g) ?? []).length;
  const cls = (sel.match(/\.[\w-]+|\[[^\]]*\]|:(?!not\b|is\b|where\b)[\w-]+/g) ?? []).length;
  const types = (sel.replace(/\[[^\]]*\]|\([^)]*\)/g, " ").match(/(^|[\s>+~])[a-z][\w-]*/g) ?? []).length;
  return ids * 10000 + cls * 100 + types;
}

function cascaded(rules: Rule[], w: number, el: Element, prop: string): string | null {
  let best: { spec: number; order: number; v: string } | null = null;
  for (const r of rules) {
    if (!applies(r.media, w)) continue;
    const d = [...r.decls].reverse().find(([p]) => p === prop);
    if (!d) continue;
    let spec = -1;
    for (const s of r.sels) {
      if (s.includes("::")) continue;
      try {
        if (el.matches(s)) spec = Math.max(spec, specificity(s));
      } catch {
      }
    }
    if (spec < 0) continue;
    if (!best || spec > best.spec || (spec === best.spec && r.order > best.order)) best = { spec, order: r.order, v: d[1] };
  }
  return best?.v ?? null;
}

function flexOf(rules: Rule[], w: number, el: Element): { grow: number; shrink: number; basis: string } {
  const f = cascaded(rules, w, el, "flex");
  let r = { grow: 0, shrink: 1, basis: "auto" };
  if (f === "none") r = { grow: 0, shrink: 0, basis: "auto" };
  else if (f === "auto") r = { grow: 1, shrink: 1, basis: "auto" };
  else if (f) {
    const p = f.split(/\s+/);
    if (p.length === 1) r = /^[\d.]+$/.test(p[0]) ? { grow: Number(p[0]), shrink: 1, basis: "0" } : { grow: 1, shrink: 1, basis: p[0] };
    else if (p.length === 2) r = /^[\d.]+$/.test(p[1]) ? { grow: Number(p[0]), shrink: Number(p[1]), basis: "0" } : { grow: Number(p[0]), shrink: 1, basis: p[1] };
    else r = { grow: Number(p[0]), shrink: Number(p[1]), basis: p[2] };
  }
  const basis = cascaded(rules, w, el, "flex-basis");
  return basis ? { ...r, basis } : r;
}

const zero = (v: string) => /^0(px|%)?$/.test(v);
const px = (v: string | null) => (v && /^\d+(\.\d+)?px$/.test(v) ? Number(v.slice(0, -2)) : 0);

type Where = { name: string; root: HTMLElement; panel: HTMLElement; buy: () => void };

function problems(rules: Rule[], w: number, at: Where, open: boolean): string[] {
  const out: string[] = [];
  const say = (s: string) => out.push(`${at.name} at ${w} px, box ${open ? "open" : "closed"}: ${s}`);
  const trade = at.panel.querySelector(".cv-trade") as HTMLElement;
  const cv = trade.querySelector(":scope > .cv") as HTMLElement;
  const body = cv.querySelector(".cv-body") as HTMLElement;
  const chart = body.querySelector(".chart") as HTMLElement;
  const box = trade.querySelector(":scope > .obox") as HTMLElement;
  const column = cascaded(rules, w, trade, "flex-direction") === "column";
  const bodyColumn = cascaded(rules, w, body, "flex-direction") === "column";
  const filled = (at.name === "the Desk" && w >= 1100) || (at.name === "/w/chart" && w > 760);
  if (column && zero(flexOf(rules, w, cv).basis)) say(".cv has a zero flex basis in a column: no height");
  if (!filled && zero(flexOf(rules, w, body).basis)) say(".cv-body has a zero flex basis in a block sized by its content");
  const rawHeight = cascaded(rules, w, chart, "height");
  const height = px(rawHeight);
  const min = px(cascaded(rules, w, chart, "min-height"));
  const bodyMin = px(cascaded(rules, w, body, "min-height"));
  const bodyH = px(cascaded(rules, w, body, "height"));
  if (!bodyColumn) {
    if (rawHeight !== "auto") say(`.chart must stretch with height: auto in row mode (${rawHeight})`);
    if (!filled && bodyMin <= 0 && bodyH <= 0) say(`.cv-body has no min-height or height in row mode (${cascaded(rules, w, body, "min-height")} / ${cascaded(rules, w, body, "height")})`);
    if (filled && flexOf(rules, w, body).grow < 1) say(".cv-body does not grow in a filled chart");
    if (filled && min !== 0) say(`.chart has non-zero min-height in a filled chart (${cascaded(rules, w, chart, "min-height")})`);
  } else {
    if (height <= 0) say(`.chart has no height of its own (${rawHeight})`);
    const f = flexOf(rules, w, chart);
    if (f.shrink > 0 && zero(f.basis)) say(".chart can shrink to nothing in its column");
  }
  if (cascaded(rules, w, chart, "position") !== "relative") say(".chart does not hold the lines' layer inside it");
  const marks = chart.querySelector(".cv-marks");
  if (marks && cascaded(rules, w, marks, "position") !== "absolute") say(".cv-marks is not inside the chart");
  if (open) {
    if (box.hidden) say("the box did not open");
    const pos = cascaded(rules, w, box, "position");
    if (pos && pos !== "static" && pos !== "relative") say(`the box is positioned (${pos})`);
    for (const p of ["margin", "margin-top", "transform", "order"]) {
      const v = cascaded(rules, w, box, p);
      if (v && /-/.test(v)) say(`the box has ${p}: ${v}`);
    }
    if (cascaded(rules, w, cv, "order") || cascaded(rules, w, box, "order")) say("an order rule moves the box or the chart");
    if (!(cv.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING)) say("the box is not after the chart");
    if (column && cascaded(rules, w, box, "width") !== "100%") say("the box is not at full width under the chart");
    if (!column) {
      const f = flexOf(rules, w, box);
      if (f.shrink !== 0 || !px(f.basis)) say(`the box beside the chart has no fixed width (${f.grow} ${f.shrink} ${f.basis})`);
    }
  }
  return out;
}

const WIDTHS = [390, 600, 760, 761, 900, 1000, 1099, 1100, 1440, 1920];

function bars() {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 1); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.push({ time: d.toISOString().slice(0, 10), open: 31, high: 33, low: 30, close: 32, volume: 1000 });
  }
  return out;
}

function server() {
  vi.stubGlobal("fetch", async (path: string) => {
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path.startsWith("/api/market/bars")) return ok({ symbol: "GLDM", bars: /[?&]size=1d(&|$)/.test(path) ? bars() : halfHours(), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z" });
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    if (path === "/api/workspace") return ok({ books: [] });
    if (path.startsWith("/api/market/info"))
      return ok({ symbol: "GLDM", name: "GLDM fund", sec_type: "STK", kind: "fund", details_src: "x", quote: { last: 32, bid: 32, ask: 32, close: 32, src: "q", words: "Delayed", state: "delayed" }, brokers: { ibkr: "Interactive Brokers", kalshi: "not on Kalshi" }, ticket: "yes" });
    return ok({ error: "no such endpoint" }, 404);
  });
}

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};

async function places(): Promise<Where[]> {
  const frame = (app: string, main: string) => {
    const a = document.createElement("div");
    a.className = app;
    const m = document.createElement("main");
    m.className = main;
    a.append(m);
    document.body.append(a);
    return { a, m };
  };
  const out: Where[] = [];
  for (const [name, app, main] of [
    ["the Desk", "ws-app", "ws"],
    ["/w/chart", "win-app", "win"],
  ] as const) {
    const { a, m } = frame(app, main);
    const p = await chartPanel({ symbol: "GLDM", state: { range: "1Y", size: "1D" }, kindOf: () => "", onNews: () => {}, onState: () => {}, ownPoll: true });
    if (name === "the Desk") m.append(Object.assign(document.createElement("div"), { className: "ws-grid" }));
    (m.querySelector(".ws-grid") ?? m).append(p.el);
    await p.show("GLDM");
    out.push({ name, root: a, panel: p.el, buy: () => (p.el.querySelector("a.buy") as HTMLElement).click() });
  }
  history.replaceState(null, "", "/market?symbol=GLDM");
  const { a, m } = frame("", "pg");
  await market(m);
  await settle();
  const chartPanelEl = (m.querySelector(".cv-trade") as HTMLElement).closest(".panel") as HTMLElement;
  out.push({ name: "the Market page", root: a, panel: chartPanelEl, buy: () => (chartPanelEl.querySelector("button.buy") as HTMLElement).click() });
  return out;
}

async function sheet(): Promise<string> {
  const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
  return fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
}

async function daytradeSheet(): Promise<string> {
  const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
  return fs.readFileSync(`${(globalThis as any).process.cwd()}/src/daytrade/daytrade.css`, "utf8");
}

async function check(css: string): Promise<string[]> {
  const rules = parse(css);
  const out: string[] = [];
  for (const at of await places()) {
    for (const r of document.querySelectorAll("#app")) r.removeAttribute("id");
    at.root.id = "app";
    for (const w of WIDTHS) out.push(...problems(rules, w, at, false));
    at.buy();
    await settle();
    for (const w of WIDTHS) out.push(...problems(rules, w, at, true));
  }
  return out;
}

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  history.replaceState(null, "", "/");
  localStorage.clear();
});

describe("the chart's block and the order box at every width, from the style sheet's rules", () => {
  it("the chart always has its height; the box beside it on a wide screen, under it at full width on a narrow one, never over it", async () => {
    server();
    expect(await check(await sheet())).toEqual([]);
  });

  it("the check sees the fault: without the narrow screen's rule for the chart's block, it has no height at 760 px and narrower", async () => {
    server();
    const css = await sheet();
    const without = css.replace(".cv-trade > .cv { flex: none; }", "");
    expect(without).not.toBe(css);
    const found = await check(without);
    for (const w of [390, 600, 760]) for (const at of ["the Desk", "/w/chart", "the Market page"]) expect(found).toContain(`${at} at ${w} px, box closed: .cv has a zero flex basis in a column: no height`);
    expect(found.some((f) => / at (761|900|1000|1099|1100|1440|1920) px/.test(f))).toBe(false);
  });

  it("gives the Scanner's chart the height it was dragged to inside main.pg", async () => {
    const rules = parse(await sheet());
    const main = document.createElement("main");
    main.className = "pg";
    const wrap = document.createElement("div");
    wrap.className = "hod-drawer-chart";
    const cv = document.createElement("div");
    cv.className = "cv";
    const body = document.createElement("div");
    body.className = "cv-body";
    const chart = document.createElement("div");
    chart.className = "chart";
    body.append(chart);
    cv.append(body);
    wrap.append(cv);
    main.append(wrap);
    document.body.append(main);
    for (const w of WIDTHS) {
      expect(cascaded(rules, w, body, "height"), `body height at ${w}`).toBe("var(--hod-chart-h, 300px)");
      expect(cascaded(rules, w, body, "min-height"), `body min-height at ${w}`).toBe("0");
      expect(cascaded(rules, w, chart, "height"), `chart height at ${w}`).toBe("100%");
      expect(cascaded(rules, w, chart, "min-height"), `chart min-height at ${w}`).toBe("0");
    }
  });

  it("keeps daytrade tile charts filling their tile box inside main.pg at desktop and mobile widths", async () => {
    const rules = parse(`${await sheet()}\n${await daytradeSheet()}`);
    const main = document.createElement("main");
    main.className = "pg";
    const grid = document.createElement("div");
    grid.className = "dt-grid dt-n4";
    const wrap = document.createElement("div");
    wrap.className = "dt-chart";
    const cv = document.createElement("div");
    cv.className = "cv";
    const body = document.createElement("div");
    body.className = "cv-body";
    const chart = document.createElement("div");
    chart.className = "chart";
    body.append(chart);
    cv.append(body);
    wrap.append(cv);
    grid.append(wrap);
    main.append(grid);
    document.body.append(main);
    for (const w of WIDTHS) {
      if (w > 760) {
        expect(cascaded(rules, w, body, "height"), `body height at ${w}`).toBe("var(--dt-tile-chart-h, var(--dt-chart-h, 240px))");
        expect(cascaded(rules, w, chart, "height"), `chart height at ${w}`).toBe("auto");
        expect(cascaded(rules, w, chart, "min-height"), `chart min-height at ${w}`).toBe("0");
      } else {
        expect(cascaded(rules, w, body, "height"), `body height at ${w}`).toBe("auto");
        expect(cascaded(rules, w, chart, "height"), `chart height at ${w}`).toBe("var(--dt-tile-chart-h, var(--dt-chart-h, 240px))");
      }
    }
  });

  it("the parse reads the rules this test leans on", async () => {
    const rules = parse(await sheet());
    const media = rules.filter((r) => r.sels.includes(".cv-trade > .cv")).map((r) => r.media);
    expect(media).toEqual([null, "(max-width: 760px)"]);
    expect(applies("(max-width: 760px)", 761)).toBe(false);
    expect(applies("(min-width: 1100px)", 1100)).toBe(true);
    expect(applies("(prefers-reduced-motion: reduce)", 390)).toBe(false);
    expect(specificity(".area-chart .chart")).toBeGreaterThan(specificity(".chart"));
    expect(specificity("main.win .area-chart .chart")).toBeGreaterThan(specificity(".cv-body > .chart"));
  });

  it("div.row wraps inline controls instead of stretching them across the window and label.row caps width", async () => {
    const css = await sheet();
    expect(css).toMatch(/div\.row\s*\{[^}]*display:\s*flex[^}]*flex-wrap:\s*wrap/);
    expect(css).toMatch(/label\.row\s*\{[^}]*max-width:\s*30rem/);
  });
});
