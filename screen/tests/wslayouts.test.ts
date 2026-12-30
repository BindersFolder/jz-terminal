import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
const remarks: [string, string][] = [];
vi.mock("../src/notices", async (real) => ({ ...(await real<object>()), say: (key: string, words: string) => void remarks.push([key, words]) }));

import { BOXED } from "../src/boxes";
import { workspace } from "../src/pages/workspace";
import { parseCommand } from "../src/command";
import { setBusFactory } from "../src/windows";
import { BUILT_INS, BUILT_IN_NAMES, REGISTRY, gridCss, type LayoutDoc } from "../src/layouts";
import { session } from "./schwabstub";
import { pickIn, typeOn } from "./chartpick";

if (!Blob.prototype.text)
  Blob.prototype.text = function (this: Blob) {
    return new Promise<string>((ok) => {
      const r = new FileReader();
      r.onload = () => ok(String(r.result));
      r.readAsText(this);
    });
  };

function weekdays() {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 4); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.push({ time: d.toISOString().slice(0, 10), open: 31, high: 34, low: 30, close: 32, volume: 1000 });
  }
  return out;
}

const WS = {
  mode: "paper",
  connection: { ok: true },
  disk: { state: "ok" },
  clock: { ny_day: "TUE 1 DEC", open: true, words: "NY OPEN" },
  books: [{ strategy: "me", mode: "paper", money: 5000, cash: 5000, value: 5000, value_src: "table books", autonomy: "auto", autonomy_src: "x", positions: [], working: [] }],
  plans: [],
  orders: [],
};
const LISTS = { lists: [{ id: 3, name: "Mine", items: ["SPY", "QQQ", "NVDA"].map((symbol) => ({ symbol, kind: "stock" })) }] };
const CLAUDE = { ready: true, messages: [], tool_calls: [], drafts: [], spent_today: 0, cap: 5, budget_pct: 0 };
const PASSED = {
  passed: true,
  order_ref: "me-20261202-SPY-BUY",
  value: 64,
  est_price: 32,
  price_src: "the last price",
  est_cost: 1,
  est_cost_src: "the cost model",
  broker: { status: "PreSubmitted", commission: 1, initial_margin_change: 0, warning: null, notices: [], src: "IBKR what-if preview (nothing placed)" },
  notices: [],
  book: { cash: 5000, held: 0, reduces: false, closes: false, src: "table books, row strategy=me mode=paper" },
  mode: "paper",
};

interface Srv {
  calls: string[];
  kept: Map<string, any>;
  marks: { starred: string[]; hidden: string[] };
  down: boolean;
  hold: Promise<void> | null;
  sendHold: Promise<void> | null;
}

function server(o: { saved?: [string, any][]; marks?: any; down?: boolean } = {}): Srv {
  const srv: Srv = { calls: [], kept: new Map(o.saved ?? []), marks: o.marks ?? { starred: [], hidden: [] }, down: o.down ?? false, hold: null, sendHold: null };
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    srv.calls.push(m === "GET" ? `GET ${path}` : `${m} ${path} ${init.body}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    const body = init.body ? JSON.parse(String(init.body)) : null;
    if (path === "/api/layouts" && m === "GET") return srv.down ? ok({ error: "the program did not answer" }, 500) : ok({ layouts: [...srv.kept].map(([name, b]) => ({ name, version: 1, body: b })), marks: srv.marks });
    if (path === "/api/layouts" && m === "POST") {
      if (BUILT_IN_NAMES.some((b) => b.toLowerCase() === body.name.toLowerCase())) return ok({ error: "a built-in layout cannot be saved over" }, 400);
      if (!srv.kept.has(body.name) && srv.kept.size >= 20) return ok({ error: "20 layouts are kept already: delete one first" }, 400);
      srv.kept.set(body.name, body.body);
      return ok({ layout: { name: body.name, body: body.body } });
    }
    const named = /^\/api\/layouts\/([^/]+)\/(rename|delete)$/.exec(path);
    if (named) {
      const n = decodeURIComponent(named[1]);
      if (named[2] === "delete" && srv.hold) await srv.hold;
      const b = srv.kept.get(n);
      srv.kept.delete(n);
      if (named[2] === "rename") srv.kept.set(body.to, b);
      return ok({ ok: true });
    }
    if (path === "/api/layout-marks") {
      srv.marks = body;
      return ok({ marks: body });
    }
    if (path.startsWith("/api/market/bars")) {
      const u = new URL(path, "http://x").searchParams;
      const daily = ["1 Y", "5 Y", "10 Y"].includes(u.get("span") ?? "1 Y");
      return ok({ symbol: u.get("symbol"), bars: daily ? weekdays() : session(390, 60), src: "made-up bars", read_at_utc: "2026-12-01T16:00:00Z", session: { day: "2026-12-01", trading: true, close: "16:00" } });
    }
    if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
    if (path === "/api/workspace") return ok(WS);
    if (path.startsWith("/api/watchlists")) return ok(LISTS);
    if (path.startsWith("/api/quotes")) return ok({ quotes: {} });
    if (path.startsWith("/api/news")) return ok({ items: [], sources: [], my_symbols: [] });
    if (path.startsWith("/api/claude")) return ok(CLAUDE);
    if (path === "/api/live") return ok({ modes: { me: { mode: "paper" } } });
    if (path === "/api/ticket/preview") return ok(PASSED);
    if (path === "/api/ticket/send") {
      if (srv.sendHold) await srv.sendHold;
      return ok({ sent: true, order_ref: "me-20261202-SPY-BUY", status: "PreSubmitted" });
    }
    if (path.startsWith("/api/ticket/drafts")) return ok({ drafts: [] });
    return ok({ error: "no such endpoint" }, 404);
  });
  return srv;
}

function hub() {
  const subs = new Map<string, Set<(m: any) => void>>();
  const posted: { name: string; m: any }[] = [];
  setBusFactory((name) => ({
    post: (m) => posted.push({ name, m }),
    on: (fn) => {
      if (!subs.has(name)) subs.set(name, new Set());
      subs.get(name)!.add(fn);
      return () => subs.get(name)!.delete(fn);
    },
  }));
  const deliver = (link: string, symbol: string) => [...(subs.get("jz.link") ?? [])].forEach((f) => f({ from: "another window", link, symbol }));
  return { posted, deliver };
}

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 30));
};

async function open(url: string) {
  history.replaceState(null, "", url);
  const app = document.createElement("div");
  app.id = "app";
  app.className = "ws-app";
  const root = document.createElement("main");
  root.className = "ws";
  app.append(root);
  document.body.append(app);
  await workspace(root);
  await settle();
  return root;
}

const q = () => new URLSearchParams(location.search);
const charts = (root: HTMLElement) => [...root.querySelectorAll("section.area-chart")] as HTMLElement[];
const chartSym = (el: HTMLElement) => el.querySelector(".wp-strip h2 .sym")?.textContent?.replace(" · ", "");
const control = (root: HTMLElement) => root.querySelector(".ws-layout") as HTMLElement;
const button = (host: ParentNode, words: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement;
const said = (root: HTMLElement) => root.querySelector(".ws-lsay")?.textContent ?? "";
const nameShown = (root: HTMLElement) => root.querySelector(".ws-lname")?.textContent;
function menu(panel: HTMLElement): HTMLElement {
  (panel.querySelector(".wp-menu") as HTMLButtonElement).click();
  return panel.querySelector(".wp-pop") as HTMLElement;
}
const sheet = (root: HTMLElement) => root.querySelector("style")?.textContent ?? "";

async function previewed(root: HTMLElement, srv: Srv, i: number) {
  (charts(root)[i].querySelector("a.buy") as HTMLAnchorElement).click();
  await settle();
  const box = charts(root)[i].querySelector("aside.obox") as HTMLElement;
  expect(box.hidden).toBe(false);
  const form = box.querySelector("form.ob-form") as HTMLFormElement;
  const set = (k: string, v: string) => {
    const el = form.elements.namedItem(k) as HTMLInputElement;
    el.value = v;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  set("shares", "2");
  set("limit_price", "31.50");
  form.dispatchEvent(new Event("submit", { cancelable: true }));
  await settle();
  const sent = srv.calls.filter((c) => c.startsWith("POST /api/ticket/preview "));
  const order = JSON.parse(sent[sent.length - 1].slice("POST /api/ticket/preview ".length));
  const sendBtn = sendOf(box);
  expect(sendBtn.disabled).toBe(false);
  return { box, order, sendBtn, symbol: (form.elements.namedItem("symbol") as HTMLInputElement).value };
}
const sendOf = (host: ParentNode) => [...host.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Send")) as HTMLButtonElement;
const ORDER_KEYS = ["symbol", "side", "shares", "order_type", "limit_price"];
const orderOf = (o: any) => Object.fromEntries(ORDER_KEYS.map((k) => [k, o[k]]));

async function sendAttempt(root: HTMLElement, srv: Srv, kept: HTMLButtonElement): Promise<any[]> {
  const n = srv.calls.length;
  for (const b of new Set([kept, ...[...root.querySelectorAll("aside.obox")].map((x) => sendOf(x)).filter(Boolean)])) {
    b.disabled = false;
    b.click();
    await settle();
  }
  return srv.calls
    .slice(n)
    .filter((c) => c.startsWith("POST /api/ticket/send "))
    .map((c) => JSON.parse(c.slice("POST /api/ticket/send ".length)));
}

function onlyPreviewedIntact(sends: any[], p: { order: any; box: HTMLElement; symbol: string }) {
  expect(sends.length).toBeLessThanOrEqual(1);
  for (const s of sends) {
    expect(orderOf(s)).toEqual(orderOf(p.order));
    expect(p.box.isConnected).toBe(true);
    expect(p.box.hidden).toBe(false);
  }
}

beforeEach(() => setBusFactory(null));
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  document.body.replaceChildren();
  localStorage.clear();
  setBusFactory(null);
  history.replaceState(null, "", "/");
});

describe("MAIN, with nothing picked", () => {
  it("is one chart and one ticket, with the plain address", async () => {
    server();
    const root = await open("/?symbol=SPY&range=5D&size=15m");
    expect([...root.querySelectorAll(".ws-grid > section.wpanel")].map((s) => s.className)).toEqual(["wpanel area-chart", "wpanel area-trade"]);
    expect(nameShown(root)).toBe("MAIN");
    expect(charts(root)[0].querySelector(".cv-ranges button[aria-pressed=true]")?.textContent).toBe("5D");
    expect([...q().keys()].filter((k) => k === "layout" || /^a\d/.test(k))).toEqual([]);
    expect(q().get("size")).toBe("15m");
    expect(said(root)).toBe("");
  });

  it("the order column has no title line of its own; its name, its handle and its dots stay", async () => {
    server();
    const root = await open("/");
    const strip = root.querySelector<HTMLElement>(".area-trade > .wp-strip")!;
    expect(strip.classList.contains("wp-bare")).toBe(true);
    expect(strip.querySelector("h2")!.textContent).toBe("Quick trade");
    const dots = strip.querySelector<HTMLButtonElement>(".more-btn")!;
    expect(dots.getAttribute("aria-label")).toMatch(/quick trade/i);
    dots.click();
    expect(dots.getAttribute("aria-expanded")).toBe("true");
    expect(root.querySelector(".area-chart > .wp-strip")!.classList.contains("wp-bare")).toBe(false);
  });

  it("an address kept from the old desk still opens, whatever panels it named", async () => {
    server();
    const root = await open("/?symbol=SPY&list=3&filter=mine&a3=~l2&a4=SPY");
    expect(nameShown(root)).toBe("MAIN");
    expect(chartSym(charts(root)[0])).toBe("SPY");
    expect(said(root)).toBe("");
  });

  it("is never locked because DESK is; each keeps its own lock", async () => {
    server();
    localStorage.setItem("ws.desk.locked", "1");
    const root = await open("/");
    expect(root.querySelector(".ws-lock-btn")!.getAttribute("aria-pressed")).toBe("false");
    (root.querySelector(".ws-lock-btn") as HTMLButtonElement).click();
    expect(localStorage.getItem("ws.main.locked")).toBe("1");
    expect(nameShown(root)).toBe("MAIN");
  });

  it("a layout saved as MAIN before stays its owner's: it opens by its name, and can be renamed and deleted", async () => {
    const srv = server({ saved: [["Main", BUILT_INS.WATCHLISTS]] });
    await open("/");
    document.body.replaceChildren();
    const root = await open("/?layout=main");
    expect(charts(root).length).toBe(1);
    expect(root.querySelectorAll(".area-watch").length).toBeGreaterThan(0);
    expect(nameShown(root)).toBe("Main");
    expect(button(control(root), "Delete").disabled).toBe(false);
    button(control(root), "Rename").click();
    const to = root.querySelector(".ws-lsay input") as HTMLInputElement;
    to.value = "Mine";
    to.form!.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect([...srv.kept.keys()]).toEqual(["Mine"]);
    document.body.replaceChildren();
    const plain = await open("/");
    expect(nameShown(plain)).toBe("MAIN");
    expect(button(control(plain), "Delete").disabled).toBe(true);
  });
});

describe("a layout saved under a built-in's name, on a computer that has no list of the saved ones yet", () => {
  it("opens by its name; the plain address still opens MAIN", async () => {
    server({ saved: [["Main", BUILT_INS.WATCHLISTS]] });
    const root = await open("/?layout=main");
    expect(nameShown(root)).toBe("Main");
    expect(root.querySelectorAll(".area-watch").length).toBeGreaterThan(0);
    expect(said(root)).toBe("");
    document.body.replaceChildren();
    localStorage.clear();
    const plain = await open("/");
    expect(nameShown(plain)).toBe("MAIN");
    expect(plain.querySelectorAll(".area-watch").length).toBe(0);
  });

  it("opens when the list comes later, unless the built-in was changed by then", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const srv = server({ saved: [["Trade", BUILT_INS.WATCHLISTS]], down: true });
    const listed = async () => {
      srv.down = false;
      await vi.advanceTimersByTimeAsync(10_000);
      await settle();
    };
    const root = await open("/?layout=TRADE");
    button(menu(charts(root)[0]), "2").click();
    await listed();
    expect(nameShown(root)).toBe("TRADE •");
    document.body.replaceChildren();
    localStorage.clear();
    srv.down = true;
    const later = await open("/?layout=TRADE");
    expect(nameShown(later)).toBe("TRADE");
    await listed();
    expect(nameShown(later)).toBe("Trade");
  });

  it("one saved under that name later does not take the open layout's place", async () => {
    const srv = server();
    const root = await open("/?layout=TRADE");
    srv.kept.set("Trade", BUILT_INS.WATCHLISTS);
    const reads = srv.calls.filter((c) => c === "GET /api/layouts").length;
    button(control(root), "Pick").click();
    button(document.querySelector(".ws-pick")!, "All layouts…").click();
    await settle();
    expect(srv.calls.filter((c) => c === "GET /api/layouts").length).toBeGreaterThan(reads);
    expect(nameShown(root)).toBe("TRADE");
  });
});

describe("DESK, picked by its name", () => {
  it("is built from the registry in today's order, at today's places, with today's address", async () => {
    server();
    const root = await open("/?layout=DESK&symbol=SPY&list=3");
    const grid = root.querySelector(".ws-grid") as HTMLElement;
    expect(grid.className).toBe("ws-grid");
    expect([...grid.querySelectorAll(":scope > section.wpanel")].map((s) => s.className)).toEqual(["wpanel area-watch", "wpanel area-chart", "wpanel area-level2", "wpanel area-trade", "wpanel area-news", "wpanel area-claude"]);
    expect(sheet(root)).toBe("");
    expect(nameShown(root)).toBe("DESK");
    const p = q();
    expect([...p.keys()].filter((k) => k === "layout" || /^a\d/.test(k))).toEqual(["layout"]);
    expect(p.get("symbol")).toBe("SPY");
    expect(said(root)).toBe("");
  });
});

describe("every built-in", () => {
  for (const name of BUILT_IN_NAMES) {
    it(`${name}: its panels, its own rules at 1440 wide, today's stacking on a phone`, async () => {
      server();
      const root = await open(`/?layout=${encodeURIComponent(name)}`);
      const d = BUILT_INS[name];
      const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
      expect(panels.map((p) => p.dataset.area)).toEqual(d.areas.map((a) => a.id));
      expect(charts(root).length).toBe(d.areas.filter((a) => a.panel === "chart").length);
      expect(nameShown(root)).toBe(name);
      if (name === "DESK") {
        expect(sheet(root)).toBe("");
        return;
      }
      expect((root.querySelector(".ws-grid") as HTMLElement).classList.contains("ws-lay")).toBe(true);
      if (BOXED.includes(name)) for (const a of d.areas) expect(sheet(root)).toContain(`.ws-grid.ws-boxed > [data-area="${a.id}"] { left: `);
      else expect(sheet(root)).toBe(gridCss(d));
      expect(sheet(root).trim().startsWith("@media (min-width: 1100px) {")).toBe(true);
      expect(sheet(root).trim().endsWith("}")).toBe(true);
      expect(sheet(root).match(/@media/g)?.length).toBe(1);
      expect(said(root)).toBe("");
    });
  }

  it("on a phone there is no layout picker", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    expect(css).toMatch(/@media \(max-width: 1099px\) \{\s*\.ws-layout \{ display: none; \}/);
  });
});

describe("the address", () => {
  it("layout= reopens the layout, each area's state from its own parameter, written back at each change", async () => {
    server();
    const root = await open(`/?layout=CHARTS%202x2&a2=NVDA~5D~5m~line~rsi~0&a3=AMD~1Y~1D~candles~volume~0`);
    const [c1, c2, c3] = charts(root);
    expect([chartSym(c1), chartSym(c2)]).toEqual(["NVDA", "AMD"]);
    expect(c1.querySelector(".cv-ranges button[aria-pressed=true]")?.textContent).toBe("5D");
    expect(c3.querySelector(".cv-ranges button[aria-pressed=true]")?.textContent).toBe("1D");
    expect(q().get("a2")).toBe("NVDA~5D~5m~line~rsi~0");
    ([...c2.querySelectorAll(".cv-ranges button")].find((b) => b.textContent === "5Y") as HTMLButtonElement).click();
    await settle();
    expect(q().get("a3")).toMatch(/^AMD~5Y~/);
    expect(q().get("a2")).toBe("NVDA~5D~5m~line~rsi~0");
    expect(q().get("range")).toBeNull();
  });

  it("several charts never take each other's picks through this device's shared ones", async () => {
    server();
    const root = await open(`/?layout=CHARTS%202x2`);
    const [c1] = charts(root);
    pickIn(c1, "type", "Line");
    await settle();
    expect(localStorage.getItem("chart.type")).toBe('"line"');
    expect(q().get("a2")).toMatch(/~line~/);
    for (const c of charts(root).slice(1)) expect(typeOn(c)).toBe("Candles▸");
    await window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "charts 3x3" } }));
    await settle();
    expect(charts(root).length).toBe(9);
    for (const c of charts(root)) expect(typeOn(c)).toBe("Candles▸");
  });
});

describe("links for each panel", () => {
  it("two charts on different links never change each other; a symbol goes once, never back", async () => {
    server();
    const h = hub();
    const root = await open(`/?layout=CHARTS%202x2&symbol=SPY`);
    const [c1, c2, c3, c4] = charts(root);
    const before = [c2, c3, c4].map(chartSym);
    h.deliver("1", "AMD");
    await settle();
    expect(chartSym(c1)).toBe("AMD");
    expect([c2, c3, c4].map(chartSym)).toEqual(before);
    h.deliver("2", "TSLA");
    await settle();
    expect([chartSym(c1), chartSym(c2)]).toEqual(["AMD", "TSLA"]);
    ([...root.querySelectorAll(".area-watch button.link.sym")].find((b) => b.textContent === "NVDA") as HTMLButtonElement).click();
    await settle();
    expect(chartSym(c1)).toBe("NVDA");
    expect(chartSym(c2)).toBe("TSLA");
    expect(h.posted.filter((p) => p.name === "jz.link")).toEqual([{ name: "jz.link", m: { from: expect.any(String), link: "1", symbol: "NVDA" } }]);
    expect(([...root.querySelectorAll(".ws-grid > section .wp-menu .ld-sq")] as HTMLElement[]).map((s) => s.title)).toEqual(["Link 1", "Link 1", "Link 2", "Link 3", "Not linked"]);
  });

  it("a panel on desk follows the workspace's symbol and its LINK as today", async () => {
    server();
    const h = hub();
    const root = await open(`/?layout=TRADE&symbol=SPY&link=2`);
    const [c1] = charts(root);
    h.deliver("2", "QQQ");
    await settle();
    expect(chartSym(c1)).toBe("QQQ");
    expect(q().get("symbol")).toBe("QQQ");
    h.deliver("1", "AMD");
    await settle();
    expect(chartSym(c1)).toBe("QQQ");
  });

  it("relinking a panel from its menu is a change of the layout; its square says the link", async () => {
    server();
    const root = await open(`/?layout=TRADE`);
    const [c1] = charts(root);
    button(menu(c1), "2").click();
    expect((c1.querySelector(".wp-menu .ld-sq") as HTMLElement).title).toBe("Link 2");
    expect(nameShown(root)).toBe("TRADE •");
  });
});

describe("the order box with several charts", () => {
  async function boxOn(root: HTMLElement, i: number) {
    (charts(root)[i].querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    return charts(root)[i].querySelector("aside.obox") as HTMLElement;
  }

  for (const name of BUILT_IN_NAMES.filter((n) => BUILT_INS[n].areas.some((a) => a.panel === "chart"))) {
    it(`${name}: BUY opens the box fully, it previews and closes as today`, async () => {
      const srv = server();
      const root = await open(`/?layout=${encodeURIComponent(name)}`);
      const box = await boxOn(root, 0);
      const panel = charts(root)[0];
      expect(box.hidden).toBe(false);
      expect(panel.classList.contains("ob-open")).toBe(true);
      expect(document.getElementById("app")!.classList.contains("ob-open")).toBe(true);
      if (name !== "DESK") {
        const area = BUILT_INS[name].areas.find((a) => a.id === panel.dataset.area)!;
        if (BOXED.includes(name)) expect(sheet(root)).toMatch(new RegExp(`data-area="${area.id}"\\][^}]*height: auto`));
        else {
          expect(sheet(root)).toBe(gridCss(BUILT_INS[name], area));
          expect(sheet(root)).toContain("max-content");
        }
      }
      const form = box.querySelector("form.ob-form") as HTMLFormElement;
      const sh = form.elements.namedItem("shares") as HTMLInputElement;
      sh.value = "2";
      sh.dispatchEvent(new Event("input", { bubbles: true }));
      const lp = form.elements.namedItem("limit_price") as HTMLInputElement;
      lp.value = "31.50";
      lp.dispatchEvent(new Event("input", { bubbles: true }));
      form.dispatchEvent(new Event("submit", { cancelable: true }));
      await settle();
      expect(srv.calls.some((c) => c.startsWith("POST /api/ticket/preview"))).toBe(true);
      (box.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
      await settle();
      expect(box.hidden).toBe(true);
      expect(panel.classList.contains("ob-open")).toBe(false);
      expect(srv.calls.some((c) => c.startsWith("POST /api/ticket/send"))).toBe(false);
    });
  }

  it("one box at a time: BUY on another chart says so in place, opens nothing and closes nothing", async () => {
    server();
    const root = await open(`/?layout=CHARTS%202x2`);
    const b1 = await boxOn(root, 0);
    const b2 = await boxOn(root, 1);
    expect(b1.hidden).toBe(false);
    expect(b2.hidden).toBe(true);
    expect(charts(root)[1].querySelector(".ob-refused")?.textContent).toBe("An order box is open on chart 1: close it first");
  });

  it("a link symbol never reaches a chart whose box is open; a tap applies it as a symbol change does today", async () => {
    server();
    const h = hub();
    const root = await open(`/?layout=CHARTS%202x2&symbol=SPY`);
    const c1 = charts(root)[0];
    const box = await boxOn(root, 0);
    const form = box.querySelector("form.ob-form") as HTMLFormElement;
    const limit = form.elements.namedItem("limit_price") as HTMLInputElement;
    const sh = form.elements.namedItem("shares") as HTMLInputElement;
    sh.value = "2";
    sh.dispatchEvent(new Event("input", { bubbles: true }));
    const sel = form.querySelector("select") as HTMLSelectElement;
    sel.value = "limit";
    sel.dispatchEvent(new Event("change", { bubbles: true }));
    limit.value = "31.50";
    limit.dispatchEvent(new Event("input", { bubbles: true }));
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    const shown = box.querySelector(".ob-out")!.innerHTML;
    const sym = chartSym(c1);
    h.deliver("1", "AMD");
    await settle();
    expect(chartSym(c1)).toBe(sym);
    expect(box.querySelector(".ob-out")!.innerHTML).toBe(shown);
    expect(limit.value).toBe("31.50");
    const pause = c1.querySelector(".ws-pause") as HTMLElement;
    expect(pause.hidden).toBe(false);
    expect(pause.textContent).toContain("LINK paused: order box open");
    button(pause, "Show AMD").click();
    await settle();
    expect(chartSym(c1)).toBe("AMD");
    expect((form.elements.namedItem("symbol") as HTMLInputElement).value).toBe("AMD");
    expect(limit.value).toBe("");
    expect(box.querySelector(".ob-out")!.textContent).toContain("The chart now shows AMD: the limit price is cleared; preview again.");
    h.deliver("1", "TSLA");
    await settle();
    (box.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
    expect(pause.hidden).toBe(true);
    expect(chartSym(c1)).toBe("AMD");
    h.deliver("1", "MSFT");
    await settle();
    expect(chartSym(c1)).toBe("MSFT");
  });

  it("while a box is open, Show here, Pick, Delete and the resize handles do nothing and say why", async () => {
    server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=Mine`);
    await boxOn(root, 0);
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    button(menu(panels[0]), "NEWS").click();
    await settle();
    expect(said(root)).toBe("An order box is open: close it first.");
    expect(panels[0].classList.contains("area-watch")).toBe(true);
    const ctl = control(root);
    button(ctl, "Pick").click();
    expect(document.querySelector(".ws-pick")).toBeNull();
    button(ctl, "Delete").click();
    expect(said(root)).toBe("An order box is open: close it first.");
    const hd = root.querySelector(".ws-h") as HTMLElement;
    hd.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 300 }));
    expect(said(root)).toBe("An order box is open: close it first.");
    expect(sheet(root)).toContain(BUILT_INS.TRADE.cols.length ? "240px" : "");
  });
});

describe("Save, Save as, Rename, Delete, Reset", () => {
  it("a built-in is never saved over; Save as keeps it under a new name; the dot says what is not saved", async () => {
    const srv = server();
    const root = await open(`/?layout=TRADE`);
    const ctl = control(root);
    expect(nameShown(root)).toBe("TRADE");
    window.dispatchEvent(new CustomEvent("station:symbol", { detail: "nvda" }));
    await settle();
    expect(nameShown(root)).toBe("TRADE");
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    button(menu(panels[0]), "NEWS").click();
    await settle();
    expect(nameShown(root)).toBe("TRADE •");
    expect(button(ctl, "Delete").disabled).toBe(true);
    button(ctl, "Save").click();
    await settle();
    expect(said(root)).toBe("TRADE is built in and is not saved over: use Save as.");
    expect(srv.kept.size).toBe(0);
    button(ctl, "Save as").click();
    const input = root.querySelector(".ws-lsay .ws-ask input") as HTMLInputElement;
    input.value = "desk";
    input.form!.dispatchEvent(new Event("submit", { cancelable: true }));
    expect(said(root)).toBe("desk is a built-in layout: pick another name.");
    button(ctl, "Save as").click();
    const input2 = root.querySelector(".ws-ask input") as HTMLInputElement;
    input2.value = "My trade";
    input2.form!.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect(srv.kept.has("My trade")).toBe(true);
    expect(nameShown(root)).toBe("My trade");
    expect(q().get("layout")).toBe("My trade");
    const kept = srv.kept.get("My trade") as LayoutDoc;
    expect(kept.areas.find((a) => a.panel === "chart")!.state.symbol).toBe("NVDA");
    expect(kept.description).toBeUndefined();
    const now = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    button(menu(now[0]), "NEWS").click();
    await settle();
    expect(nameShown(root)).toBe("My trade •");
    button(ctl, "Reset").click();
    await settle();
    expect(nameShown(root)).toBe("My trade");
    button(ctl, "Rename").click();
    const r = root.querySelector(".ws-ask input") as HTMLInputElement;
    r.value = "Swing two";
    r.form!.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect([...srv.kept.keys()]).toEqual(["Swing two"]);
    expect(nameShown(root)).toBe("Swing two");
    expect(q().get("layout")).toBe("Swing two");
    button(ctl, "Delete").click();
    expect(said(root)).toContain("Delete Swing two?");
    button(root.querySelector(".ws-lsay")!, "Delete").click();
    await settle();
    expect(srv.kept.size).toBe(0);
    expect(nameShown(root)).toBe("MAIN");
    expect(q().get("layout")).toBeNull();
  });

  it("picking another layout with changes not saved asks once in place", async () => {
    server();
    const root = await open(`/?layout=TRADE`);
    const [c1] = charts(root);
    button(menu(c1), "1").click();
    const ctl = control(root);
    button(ctl, "Pick").click();
    button(document.querySelector(".ws-pick")!, "SWING").click();
    await settle();
    expect(said(root)).toContain("TRADE has changes not saved.");
    expect(nameShown(root)).toBe("TRADE •");
    button(root, "Open SWING").click();
    await settle();
    expect(nameShown(root)).toBe("SWING");
  });
});

describe("where layouts are kept", () => {
  it("a saved layout in the address opens from the program; one that cannot be read shows MAIN and says why", async () => {
    server({ saved: [["Mine", BUILT_INS["CHARTS 2x2"]], ["Broken", { version: 9 }]] });
    const root = await open(`/?layout=Mine`);
    expect(charts(root).length).toBe(4);
    expect(nameShown(root)).toBe("Mine");
    document.body.replaceChildren();
    const r2 = await open(`/?layout=Broken`);
    expect(nameShown(r2)).toBe("MAIN");
    expect(said(r2)).toBe("Saved layout could not be read: showing MAIN (Broken: it is from a newer version (9)).");
  });

  it("the program not answering: MAIN and one line, tried again at the next poll; nothing saved over the program's list", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const srv = server({ saved: [["Mine", BUILT_INS.WATCHLISTS]], down: true });
    const root = await open(`/?layout=Mine`);
    expect(nameShown(root)).toBe("MAIN");
    expect(remarks.find((x) => x[0] === "layouts.read")![1]).toContain("showing MAIN");
    srv.down = false;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(nameShown(root)).toBe("Mine");
    expect(said(root)).toBe("");
    expect(srv.calls.filter((c) => c.startsWith("POST"))).toEqual([]);
  });
});

describe("the command line", () => {
  it("`layout` lists, `layout NAME` opens, LAYOUT alone is still a symbol", async () => {
    expect(parseCommand("layout")).toEqual({ kind: "layout", name: null });
    expect(parseCommand("layout My trade")).toEqual({ kind: "layout", name: "My trade" });
    expect(parseCommand("LAYOUT")).toEqual({ kind: "symbol", symbol: "LAYOUT" });
    server({ saved: [["Mine", BUILT_INS.TRADE]], marks: { starred: ["Mine"], hidden: ["DAY"] } });
    const root = await open("/");
    const told: string[] = [];
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: null, say: (t: string) => told.push(t) } }));
    expect(told[0]).toBe("Layouts: MAIN, READ, DESK, DUAL DESK, TRADE, SWING, CHARTS 2x2, CHARTS 3x3, WATCHLISTS, ACCOUNT, RESEARCH, STOCK 1, STOCK 2, STOCK 3, ORDER, DAY TRADE, STOCK, ★Mine. Type layout and a name to open one.");
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "mine", say: (t: string) => told.push(t) } }));
    await settle();
    expect(nameShown(root)).toBe("Mine");
    expect(told[1]).toBe("Layout Mine");
  });
});

describe("the layout library", () => {
  async function lib(root: HTMLElement) {
    button(control(root), "Pick").click();
    button(document.querySelector(".ws-pick")!, "All layouts…").click();
    await settle();
    return document.querySelector(".lib") as HTMLElement;
  }
  const rowNames = (l: HTMLElement) => [...l.querySelectorAll(".lib-row .lib-name")].map((b) => b.textContent);

  it("lists the built-ins and Jeszie's own; stars order Pick; an unchecked one leaves Pick but stays here; MAIN and DESK stay checked", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE], ["Zed", BUILT_INS.DAY]] });
    const root = await open("/");
    let l = await lib(root);
    expect(rowNames(l)).toEqual([...BUILT_IN_NAMES, "Mine", "Zed"]);
    expect((l.querySelector(".lib-row .lib-check") as HTMLButtonElement).disabled).toBe(true);
    const row = (n: string) => [...l.querySelectorAll(".lib-row")].find((r) => r.querySelector(".lib-name")?.textContent === n) as HTMLElement;
    (row("Zed").querySelector(".lib-star") as HTMLButtonElement).click();
    await settle();
    l = document.querySelector(".lib") as HTMLElement;
    (row("SWING").querySelector(".lib-star") as HTMLButtonElement).click();
    await settle();
    l = document.querySelector(".lib") as HTMLElement;
    (row("DAY").querySelector(".lib-check") as HTMLButtonElement).click();
    await settle();
    l = document.querySelector(".lib") as HTMLElement;
    expect(srv.marks).toEqual({ starred: ["Zed", "SWING"], hidden: ["DAY"] });
    expect(rowNames(l)).toEqual(["SWING", "MAIN", "READ", "DESK", "DUAL DESK", "TRADE", "DAY", "CHARTS 2x2", "CHARTS 3x3", "WATCHLISTS", "ACCOUNT", "RESEARCH", "STOCK 1", "STOCK 2", "STOCK 3", "ORDER", "DAY TRADE", "STOCK", "Zed", "Mine"]);
    button(l, "✕").click();
    button(control(root), "Pick").click();
    expect([...document.querySelectorAll(".ws-pick button")].map((b) => b.textContent)).toEqual(["★ SWING", "MAIN", "READ", "DESK", "DUAL DESK", "TRADE", "CHARTS 2x2", "CHARTS 3x3", "WATCHLISTS", "ACCOUNT", "RESEARCH", "STOCK 1", "STOCK 2", "STOCK 3", "ORDER", "DAY TRADE", "STOCK", "★ Zed", "Mine", "All layouts…"]);
    button(document.querySelector(".ws-pick")!, "All layouts…").click();
    await settle();
    button(document.querySelector(".lib")!, "Reset list").click();
    await settle();
    expect(srv.marks).toEqual({ starred: [], hidden: [] });
    expect([...srv.kept.keys()]).toEqual(["Mine", "Zed"]);
  });

  it("the miniature is the layout's own areas; arrows move, Enter uses", async () => {
    server();
    const root = await open("/");
    const l = await lib(root);
    const list = l.querySelector(".lib-list") as HTMLElement;
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    list.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    const now = document.querySelector(".lib") as HTMLElement;
    expect(now.querySelector(".lib-title")?.textContent).toBe("DAY · built in");
    const boxes = [...now.querySelectorAll(".lib-mini .lib-box")] as HTMLElement[];
    expect(boxes.map((b) => [b.textContent, b.style.gridArea])).toEqual(BUILT_INS.DAY.areas.map((a) => [REGISTRY[a.panel].name, `${a.row} / ${a.col} / span ${a.rowSpan} / span ${a.colSpan}`]));
    expect(now.querySelector(".lib-counts")?.textContent).toBe("8 panels · 1 chart");
    expect(now.querySelector(".lib-desc")?.textContent).toBe(BUILT_INS.DAY.description);
    (now.querySelector(".lib-list") as HTMLElement).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(document.querySelector(".lib")).toBeNull();
    expect(nameShown(root)).toBe("DAY");
  });

  function importFile(text: string) {
    button(document.querySelector(".lib")!, "Import").click();
    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    Object.defineProperty(input, "files", { value: [new File([text], "x.json", { type: "application/json" })] });
    input.dispatchEvent(new Event("change"));
  }
  const libSaid = () => document.querySelector(".lib-say")?.textContent ?? "";

  it("Export then Import gives the same layout under a new name", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.SWING]] });
    let file = "";
    Object.assign(URL, { createObjectURL: (b: Blob) => (void b.text().then((t) => (file = t)), "blob:x"), revokeObjectURL: () => {} });
    const clicked = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    const root = await open("/");
    await lib(root);
    const row = [...document.querySelectorAll(".lib-row .lib-name")].find((b) => b.textContent === "Mine") as HTMLButtonElement;
    row.click();
    button(document.querySelector(".lib")!, "Export").click();
    await settle();
    expect(clicked).toHaveBeenCalled();
    expect(JSON.parse(file).name).toBe("Mine");
    importFile(file);
    await settle();
    expect(libSaid()).toContain('The file\'s name "Mine" cannot be used.');
    const ask = document.querySelector(".lib .ws-ask input") as HTMLInputElement;
    ask.value = "Mine again";
    ask.form!.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect(srv.kept.get("Mine again")).toEqual(srv.kept.get("Mine"));
  });

  it("Import refuses a malformed file, a built-in name, a 21st layout and a 25th panel; markup stays text", async () => {
    const twenty: [string, any][] = Array.from({ length: 20 }, (_, i) => [`L${i}`, BUILT_INS.TRADE]);
    let srv = server();
    let root = await open("/");
    await lib(root);
    importFile("{ not json");
    await settle();
    expect(libSaid()).toBe("Not imported: the file is not JSON.");
    const twentyFive = { name: "Many", version: 2, cols: Array(5).fill("1fr"), rows: ["1fr"], areas: Array.from({ length: 5 }, (_, i) => ({ col: i + 1, row: 1, active: 0, tabs: Array.from({ length: 5 }, () => ({ panel: "chart", link: "1", state: {} })) })) };
    importFile(JSON.stringify(twentyFive));
    await settle();
    expect(libSaid()).toBe("Not imported: it has more than 24 panels.");
    importFile(JSON.stringify({ ...BUILT_INS.TRADE, name: "TRADE" }));
    await settle();
    expect(libSaid()).toContain("TRADE is a built-in layout: pick another name.");
    importFile(JSON.stringify({ ...BUILT_INS.TRADE, name: "<img src=x onerror=alert(1)>", description: "<b>bold</b><script>x()</script>" }));
    await settle();
    expect(document.querySelector(".lib img, .lib b, .lib script")).toBeNull();
    expect(libSaid()).toContain('"<img src=x onerror=alert(1)>"');
    const ask = document.querySelector(".lib .ws-ask input") as HTMLInputElement;
    ask.value = "Marked";
    ask.form!.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect(srv.kept.get("Marked").description).toBe("<b>bold</b><script>x()</script>");
    expect(document.querySelector(".lib-title")?.textContent).toBe("Marked");
    expect(document.querySelector(".lib-desc")?.textContent).toBe("<b>bold</b><script>x()</script>");
    expect(document.querySelector(".lib b, .lib script")).toBeNull();
    document.body.replaceChildren();
    srv = server({ saved: twenty });
    root = await open("/");
    await lib(root);
    importFile(JSON.stringify({ ...BUILT_INS.TRADE, name: "One more" }));
    await settle();
    expect(libSaid()).toBe("Not imported: 20 layouts are kept already. Delete one first.");
    expect(srv.kept.size).toBe(20);
  });

  it("Import and saved-layout fallback contain deep nesting, __proto__/constructor keys, and huge arrays without throwing", async () => {
    const deepJson =
      '{"name":"Deep","version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart","state":{"settings":' +
      '{"a":'.repeat(2500) +
      "1" +
      "}".repeat(2500) +
      "}}]}]}";
    const protoJson =
      '{"name":"Proto","__proto__":{"polluted":1},"constructor":{"prototype":{"polluted":1}},"version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[{"panel":"chart"}]}]}';
    const hugeArrJson = `{"name":"Huge","version":2,"cols":["1fr"],"rows":["1fr"],"areas":[{"col":1,"row":1,"tabs":[${Array(4000).fill("0").join(",")}]}]}`;

    const srv = server({ saved: [["CorruptProto", JSON.parse(protoJson)]] });
    const root = await open("/?layout=CorruptProto");
    expect(nameShown(root)).toBe("MAIN");
    expect(said(root)).toContain("Saved layout could not be read: showing MAIN");

    await lib(root);
    for (const payload of [deepJson, protoJson, hugeArrJson]) {
      importFile(payload);
      await settle();
      expect(libSaid()).toMatch(/^Not imported:/);
    }
    expect(({} as any).polluted).toBeUndefined();
    expect(srv.kept.size).toBe(1);
    expect(nameShown(root)).toBe("MAIN");
  });

  it("opens saved layouts at exact 20,000 nodes and depth 16, and falls back to MAIN at 20,001 nodes and depth 17", async () => {
    const countNodes = (v: unknown): number => {
      if (!v || typeof v !== "object") return 1;
      let sum = 1;
      for (const c of Array.isArray(v) ? v : Object.values(v)) sum += countNodes(c);
      return sum;
    };
    const makeWithNodes = (totalNodes: number) => {
      const doc = {
        version: 2,
        cols: ["1fr"],
        rows: ["1fr"],
        areas: [
          {
            col: 1,
            row: 1,
            active: 0,
            tabs: [
              { panel: "chart" },
              { panel: "chart", state: { settings: { arr: [] as number[] } } },
            ],
          },
        ],
      };
      doc.areas[0].tabs[1].state!.settings.arr = Array(totalNodes - countNodes(doc)).fill(0);
      return doc;
    };
    const makeWithDepth = (targetDepth: number) => {
      let inner: Record<string, unknown> = { leaf: 1 };
      for (let d = targetDepth; d > 6; d--) inner = { n: inner };
      return {
        version: 2,
        cols: ["1fr"],
        rows: ["1fr"],
        areas: [{ col: 1, row: 1, active: 0, tabs: [{ panel: "chart", state: { settings: inner } }] }],
      };
    };

    const nodes20000 = makeWithNodes(20_000);
    const nodes20001 = makeWithNodes(20_001);
    const depth16 = makeWithDepth(16);
    const depth17 = makeWithDepth(17);
    expect(countNodes(nodes20000)).toBe(20_000);
    expect(countNodes(nodes20001)).toBe(20_001);

    server({
      saved: [
        ["Nodes20000", nodes20000],
        ["Nodes20001", nodes20001],
        ["Depth16", depth16],
        ["Depth17", depth17],
      ],
    });

    localStorage.clear();
    const rOkNodes = await open("/?layout=Nodes20000");
    expect(nameShown(rOkNodes)).toBe("Nodes20000");
    expect(said(rOkNodes)).toBe("");
    expect(rOkNodes.querySelectorAll("section.wpanel").length).toBe(1);
    rOkNodes.parentElement?.remove();

    localStorage.clear();
    const rBadNodes = await open("/?layout=Nodes20001");
    expect(nameShown(rBadNodes)).toBe("MAIN");
    expect(said(rBadNodes)).toBe("Saved layout could not be read: showing MAIN (Nodes20001: it has too many nested items).");
    expect(rBadNodes.querySelectorAll("section.wpanel").length).toBe(2);
    rBadNodes.parentElement?.remove();

    localStorage.clear();
    const rOkDepth = await open("/?layout=Depth16");
    expect(nameShown(rOkDepth)).toBe("Depth16");
    expect(said(rOkDepth)).toBe("");
    expect(rOkDepth.querySelectorAll("section.wpanel").length).toBe(1);
    rOkDepth.parentElement?.remove();

    localStorage.clear();
    const rBadDepth = await open("/?layout=Depth17");
    expect(nameShown(rBadDepth)).toBe("MAIN");
    expect(said(rBadDepth)).toBe("Saved layout could not be read: showing MAIN (Depth17: it is nested too deeply).");
    expect(rBadDepth.querySelectorAll("section.wpanel").length).toBe(2);
  });

  it("stars and checkmarks that cannot be read: all shown, none starred, said; nothing saved over the program's", async () => {
    const srv = server({ down: true });
    const root = await open("/");
    const l = await lib(root);
    expect(l.textContent).toContain("Stars and checkmarks could not be read: every layout is shown, none starred.");
    expect(([...l.querySelectorAll(".lib-check")] as HTMLButtonElement[]).every((b) => b.disabled)).toBe(true);
    (l.querySelector(".lib-star") as HTMLButtonElement).click();
    await settle();
    expect(srv.calls.filter((c) => c.startsWith("POST /api/layout-marks"))).toEqual([]);
  });
});

describe("a Send needs the Preview of the order on screen", () => {
  it("DESK, box intact: a linked symbol arriving with a Preview ready changes neither chart nor box; Send posts the previewed order or nothing", async () => {
    const srv = server();
    const h = hub();
    const root = await open(`/?symbol=SPY&link=2`);
    const p = await previewed(root, srv, 0);
    const c1 = charts(root)[0];
    expect(chartSym(c1)).toBe("SPY");
    h.deliver("2", "AMD");
    await settle();
    expect(chartSym(c1)).toBe("SPY");
    expect(p.symbol).toBe("SPY");
    expect(((p.box.querySelector("form.ob-form") as HTMLFormElement).elements.namedItem("symbol") as HTMLInputElement).value).toBe("SPY");
    expect((c1.querySelector(".ws-pause") as HTMLElement).hidden).toBe(false);
    const sends = await sendAttempt(root, srv, p.sendBtn);
    onlyPreviewedIntact(sends, p);
    for (const s of sends) expect(s.symbol).toBe("SPY");
  });
  it("box intact, relink refused: while a box is open no panel can be relinked to any link; the Send posts only the previewed order", async () => {
    const srv = server();
    const root = await open(`/?layout=CHARTS%202x2`);
    const p = await previewed(root, srv, 0);
    for (const panel of [charts(root)[0], charts(root)[1]]) {
      const before = (panel.querySelector(".wp-menu .ld-sq") as HTMLElement).title;
      const was = panel.querySelector(".wp-menu .ld-sq")!.className;
      for (const k of ["desk", "none", "1", "2", "3"]) {
        button(menu(panel), k).click();
        await settle();
        expect(said(root)).toBe("An order box is open: close it first.");
        expect((panel.querySelector(".wp-menu .ld-sq") as HTMLElement).title).toBe(before);
        expect(panel.querySelector(".wp-menu .ld-sq")!.className).toBe(was);
        expect(nameShown(root)).toBe("CHARTS 2x2");
      }
    }
    onlyPreviewedIntact(await sendAttempt(root, srv, p.sendBtn), p);
  });
  const BUSY = "An order box is open: close it first.";
  const closeBox = async (box: HTMLElement) => {
    (box.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
  };

  it("box intact, refused: a layout switch (Pick, the layout command) with a Preview ready changes nothing; the Send posts only the previewed order", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=Mine`);
    const p = await previewed(root, srv, 0);
    button(control(root), "Pick").click();
    expect(document.querySelector(".ws-pick")).toBeNull();
    const told: string[] = [];
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "CHARTS 3x3", say: (t: string) => told.push(t) } }));
    await settle();
    expect(told).toEqual([BUSY]);
    expect(nameShown(root)).toBe("Mine");
    expect(charts(root).length).toBe(1);
    expect(p.box.isConnected).toBe(true);
    onlyPreviewedIntact(await sendAttempt(root, srv, p.sendBtn), p);
  });

  it("box intact, refused: a panel moved, swapped, replaced or resized with a Preview ready changes nothing; the Send posts only the previewed order", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=Mine`);
    const p = await previewed(root, srv, 0);
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    const css = sheet(root);
    let pressed = 0;
    for (const panel of panels) {
      for (const t of ["WATCHLIST", "BOOKS", "CHART", "ORDERS", "NEWS", "ASKJ"]) {
        const m = panel.querySelector(".wp-menu") ? menu(panel) : null;
        const b = m ? button(m, t) : undefined;
        if (!b) continue;
        b.click();
        await settle();
        expect(said(root)).toBe(BUSY);
        pressed++;
        root.querySelector(".ws-lsay")!.textContent = "";
      }
    }
    expect(pressed).toBeGreaterThan(4);
    const hd = root.querySelector(".ws-h") as HTMLElement;
    hd.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 300 }));
    window.dispatchEvent(new MouseEvent("pointermove", { clientX: 400 }));
    window.dispatchEvent(new MouseEvent("pointerup"));
    hd.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(sheet(root)).toBe(css);
    expect(nameShown(root)).toBe("Mine");
    expect([...root.querySelectorAll(".ws-grid > section.wpanel")]).toEqual(panels);
    expect(p.box.isConnected).toBe(true);
    onlyPreviewedIntact(await sendAttempt(root, srv, p.sendBtn), p);
  });

  it("box intact, refused: a delete with a Preview ready is refused; one answered after the box opened waits for it to close, and the Send posts only the previewed order", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=Mine`);
    let release!: () => void;
    srv.hold = new Promise<void>((r) => (release = r));
    button(control(root), "Delete").click();
    const yes = [...root.querySelectorAll(".ws-lsay button")].find((b) => b.textContent === "Delete") as HTMLButtonElement;
    yes.click();
    const p = await previewed(root, srv, 0);
    release();
    await settle();
    expect(nameShown(root)).toBe("Mine");
    expect(charts(root).length).toBe(1);
    expect(p.box.isConnected).toBe(true);
    expect(said(root)).toBe("Deleted Mine. The layout changes when the order box is closed.");
    onlyPreviewedIntact(await sendAttempt(root, srv, p.sendBtn), p);
    await closeBox(p.box);
    expect(nameShown(root)).toBe("MAIN");
    expect(said(root)).not.toContain("closed");
  });

  it("box intact, refused: a refresh in the background that would rebuild the layout waits for the box; the Send posts only the previewed order", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const srv = server({ saved: [["Mine", BUILT_INS.WATCHLISTS]], down: true });
    const root = await open(`/?layout=Mine`);
    expect(nameShown(root)).toBe("MAIN");
    const p = await previewed(root, srv, 0);
    srv.down = false;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(nameShown(root)).toBe("MAIN");
    expect(p.box.isConnected).toBe(true);
    expect(said(root)).toBe("The layout changes when the order box is closed.");
    onlyPreviewedIntact(await sendAttempt(root, srv, p.sendBtn), p);
    await closeBox(p.box);
    expect(nameShown(root)).toBe("Mine");
    expect(said(root)).toBe("");
  });
});

describe("a Send after the box or its chart was torn down or replaced posts nothing", () => {
  const closeBox = async (box: HTMLElement) => {
    (box.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
  };
  const strict = async (root: HTMLElement, srv: Srv, p: { box: HTMLElement; sendBtn: HTMLButtonElement }) => {
    expect(p.box.isConnected && !p.box.hidden && !p.sendBtn.disabled).toBe(false);
    expect(await sendAttempt(root, srv, p.sendBtn)).toEqual([]);
  };

  it("the box closed: its old Send posts nothing", async () => {
    const srv = server();
    const root = await open(`/?symbol=SPY`);
    const p = await previewed(root, srv, 0);
    await closeBox(p.box);
    await strict(root, srv, p);
  });
  it("a layout switch", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=Mine`);
    const p = await previewed(root, srv, 0);
    await closeBox(p.box);
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "CHARTS 3x3", say: () => {} } }));
    await settle();
    expect(nameShown(root)).toBe("CHARTS 3x3");
    await strict(root, srv, p);
  });
  it("a panel replaced by Show here", async () => {
    const srv = server();
    const root = await open(`/?layout=CHARTS%202x2`);
    const p = await previewed(root, srv, 0);
    await closeBox(p.box);
    const panel = charts(root)[0];
    button(menu(panel), "BOOKS").click();
    await settle();
    expect(panel.isConnected).toBe(false);
    await strict(root, srv, p);
  });
  it("a layout deleted", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=Mine`);
    const p = await previewed(root, srv, 0);
    await closeBox(p.box);
    button(control(root), "Delete").click();
    ([...root.querySelectorAll(".ws-lsay button")].find((b) => b.textContent === "Delete") as HTMLButtonElement).click();
    await settle();
    expect(nameShown(root)).toBe("MAIN");
    await strict(root, srv, p);
  });
  it("a background rebuild", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const srv = server({ saved: [["Mine", BUILT_INS.WATCHLISTS]], down: true });
    const root = await open(`/?layout=Mine`);
    const p = await previewed(root, srv, 0);
    await closeBox(p.box);
    srv.down = false;
    await vi.advanceTimersByTimeAsync(10_000);
    await settle();
    expect(nameShown(root)).toBe("Mine");
    await strict(root, srv, p);
  });
});

describe("a box opened while a rebuild awaits its panels", () => {
  it("Show here: the chart stays, the rebuild is abandoned and said", async () => {
    const srv = server();
    const root = await open(`/?layout=CHARTS%202x2`);
    const second = charts(root)[1];
    button(menu(second), "BOOKS").click();
    (charts(root)[0].querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(second.isConnected).toBe(true);
    expect(charts(root).length).toBe(4);
    expect(said(root)).toBe("An order box opened: the layout was not changed.");
    expect(srv.calls.some((c) => c.startsWith("POST /api/ticket/send"))).toBe(false);
  });
  it("a layout switch: the old layout and its box stay; the switch is done once the box closes", async () => {
    server();
    const root = await open(`/?layout=CHARTS%202x2`);
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "CHARTS 3x3", say: () => {} } }));
    (charts(root)[0].querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(charts(root).length).toBe(4);
    const box = charts(root)[0].querySelector("aside.obox") as HTMLElement;
    expect(box.hidden).toBe(false);
    expect(said(root)).toBe("An order box opened: the layout was not changed.");
    (box.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
    expect(charts(root).length).toBe(9);
  });
});

describe("an answer and an abandoned switch that outlive the box", () => {
  const closeIt = async (box: HTMLElement) => {
    (box.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();
    await settle();
  };
  it("a Send's answer that comes after the box was closed and the layout switched is still on the screen", async () => {
    const srv = server();
    const root = await open(`/?layout=CHARTS%202x2`);
    const p = await previewed(root, srv, 0);
    let release!: () => void;
    srv.sendHold = new Promise<void>((r) => (release = r));
    p.sendBtn.click();
    await settle();
    await closeIt(p.box);
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "CHARTS 3x3", say: () => {} } }));
    await settle();
    expect(charts(root).length).toBe(9);
    release();
    await settle();
    expect(root.querySelector(".ob-told")).not.toBeNull();
  });
  it("an abandoned switch keeps the old name and address and its line", async () => {
    const srv = server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const root = await open(`/?layout=CHARTS%202x2`);
    void srv;
    const told: string[] = [];
    window.dispatchEvent(new CustomEvent("station:layout", { detail: { name: "Mine", say: (t: string) => told.push(t) } }));
    (charts(root)[0].querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(nameShown(root)).toBe("CHARTS 2x2");
    expect(new URLSearchParams(location.search).get("layout")).toBe("CHARTS 2x2");
    expect(said(root)).toBe("An order box opened: the layout was not changed.");
  });
});

describe("Stack chart", () => {
  it("adds independent charts below the chosen chart with a symbol and interval on each", async () => {
    server();
    const root = await open("/?symbol=SPY");
    const first = charts(root)[0];
    button(menu(first), "Stack chart").click();
    await settle();
    expect(charts(root)).toHaveLength(2);
    const second = charts(root)[1];
    expect(sheet(root)).toContain(`[data-area="${first.dataset.area}"] { grid-area: 1 / 1 /`);
    expect(sheet(root)).toContain(`[data-area="${second.dataset.area}"] { grid-area: 2 / 1 /`);
    for (const el of [first, second]) {
      expect(chartSym(el)).toBe("SPY");
      expect(el.querySelector(".cv-foot .chart-menus")?.textContent).toContain("Show ");
    }
    const form = second.querySelector("form.cv-sym")!;
    form.querySelector("input")!.value = "NVDA";
    form.dispatchEvent(new Event("submit", { cancelable: true }));
    await settle();
    expect(charts(root).map(chartSym)).toEqual(["SPY", "NVDA"]);
    button(menu(second), "Stack chart").click();
    await settle();
    expect(charts(root).map(chartSym)).toEqual(["SPY", "NVDA", "NVDA"]);
    root.querySelector<HTMLButtonElement>(".ws-lock-btn")!.click();
    button(menu(first), "Stack chart").click();
    await settle();
    expect(charts(root)).toHaveLength(3);
    expect(said(root)).toContain("locked");
  });
});

describe("dragged sizes", () => {
  it("stay with their layout in this browser, as no change to save, until Reset", async () => {
    server({ saved: [["Mine", BUILT_INS.TRADE]] });
    const drag = (root: HTMLElement, by: number) => {
      const hd = root.querySelector(".ws-h-col") as HTMLElement;
      hd.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, clientX: 300 }));
      window.dispatchEvent(new MouseEvent("pointermove", { clientX: 300 + by }));
      window.dispatchEvent(new MouseEvent("pointerup"));
    };
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({ left: 0, top: 0, right: 1200, bottom: 800, width: 1200, height: 800, x: 0, y: 0, toJSON() {} } as DOMRect);
    try {
      for (const at of ["/", "/?layout=DESK", "/?layout=Mine"]) {
        const root = await open(at);
        const first = sheet(root);
        const shown = nameShown(root);
        const reset = () => button(control(root), "Reset").disabled;
        expect(reset()).toBe(true);
        drag(root, 0);
        expect(sheet(root)).toBe(first);
        drag(root, -40);
        const after = sheet(root);
        expect(after).not.toBe(first);
        expect(nameShown(root), "nothing to save").toBe(shown);
        expect(reset()).toBe(false);
        root.remove();
        const again = await open(at);
        expect(sheet(again)).toBe(after);
        expect(nameShown(again)).toBe(shown);
        button(control(again), "Reset").click();
        await settle();
        expect(sheet(again)).toBe(first);
        again.remove();
        const last = await open(at);
        expect(sheet(last)).toBe(first);
        last.remove();
      }
    } finally {
      spy.mockRestore();
    }
  });
});

describe("resize handle clipping", () => {
  it("clips DESK row resize handle to cols 3-4 so it never overlaps watch or chart", async () => {
    const orig = window.getComputedStyle.bind(window);
    const spy = vi.spyOn(window, "getComputedStyle").mockImplementation((el: Element, pseudo?: string | null) => {
      const base = orig(el, pseudo);
      if (el instanceof HTMLElement && el.classList.contains("ws-grid")) {
        return new Proxy(base, {
          get(target, prop) {
            if (prop === "gridTemplateColumns") return "195px 686px 250px 225px";
            if (prop === "gridTemplateRows") return "288px 288px";
            if (prop === "columnGap") return "4px";
            if (prop === "rowGap") return "4px";
            const v = Reflect.get(target, prop, target);
            return typeof v === "function" ? v.bind(target) : v;
          },
        });
      }
      return base;
    });
    try {
      server();
      const root = await open("/?layout=DESK");
      const rowHandles = [...root.querySelectorAll<HTMLElement>(".ws-h-row")];
      expect(rowHandles).toHaveLength(1);
      expect(Number.parseFloat(rowHandles[0].style.left)).toBe(889);
      expect(Number.parseFloat(rowHandles[0].style.width)).toBe(479);
      expect(rowHandles[0].style.right).toBe("auto");
      expect([rowHandles[0].style.top, rowHandles[0].style.height], "over the 4 px gap at 288").toEqual(["286px", "8px"]);
    } finally {
      spy.mockRestore();
    }
  });
});
