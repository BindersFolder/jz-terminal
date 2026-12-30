import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { workspace } from "../src/pages/workspace";
import { singlePanel } from "../src/pages/single";
import * as windowsMod from "../src/windows";
import {
  DOCK_BUS,
  DOCK_COMMITTED_CAP,
  DOCK_COMMIT_MS,
  DOCK_HANDOFF_PREFIX,
  DOCK_MISSING_ORIGIN_WORDS,
  DOCK_NO_LOCKS_WORDS,
  DOCK_ORIGIN_HANDOFF_MS,
  DOCK_ORIGIN_MAX,
  DOCK_TTL_MS,
  bus,
  claimDockRequest,
  consumeDockOrigin,
  openWindow,
  panelOf,
  setBusFactory,
} from "../src/windows";
import { BUILT_INS, reconcileArea, type LayoutDoc } from "../src/layouts";
import { session } from "./schwabstub";
import { clearTimersAfterEach } from "./timers";

clearTimersAfterEach();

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
const LISTS = {
  lists: [
    { id: 1, name: "Bot 1", items: [{ symbol: "GLDM", kind: "fund" }] },
    { id: 3, name: "Mine", items: [{ symbol: "SPY", kind: "stock" }, { symbol: "NVDA", kind: "stock" }] },
  ],
};
const CLAUDE = { ready: true, messages: [], tool_calls: [], drafts: [], spent_today: 0, cap: 5, budget_pct: 0 };

function server(saved: [string, any][] = [], extra: Record<string, any> = {}) {
  const calls: string[] = [];
  const kept = new Map<string, any>(saved);
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const m = init.method ?? "GET";
    calls.push(`${m} ${path}`);
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    for (const [k, v] of Object.entries(extra)) {
      if (path.startsWith(k)) return ok(typeof v === "function" ? await v(path) : v);
    }
    if (path === "/api/layouts" && m === "GET") {
      return ok({ layouts: [...kept].map(([name, body]) => ({ name, version: body.version ?? 2, body })), marks: { starred: [], hidden: [] } });
    }
    if (path === "/api/layouts" && m === "POST") {
      const body = JSON.parse(String(init.body));
      kept.set(body.name, body.body);
      return ok({ layout: { name: body.name, body: body.body } });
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
    return ok({ error: "no such endpoint" }, 404);
  });
  return { calls, kept };
}

function hub() {
  const subs = new Map<string, Set<(m: any) => void>>();
  const posted: { name: string; m: any }[] = [];
  setBusFactory((name) => ({
    post: (m) => {
      posted.push({ name, m });
      for (const fn of [...(subs.get(name) ?? [])]) fn(m);
    },
    on: (fn) => {
      if (!subs.has(name)) subs.set(name, new Set());
      subs.get(name)!.add(fn);
      return () => subs.get(name)!.delete(fn);
    },
  }));
  return { posted };
}

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 30));
};

async function freshWorkspacePageLoad() {
  vi.resetModules();
  vi.doMock("../src/windows", () => windowsMod);
  return import("../src/pages/workspace");
}

async function openWs(url: string, workspaceId?: string, opts?: { preserveHistoryState?: boolean }) {
  history.replaceState(opts?.preserveHistoryState ? history.state : null, "", url);
  const app = document.createElement("div");
  app.id = "app";
  app.className = "ws-app";
  const root = document.createElement("main");
  root.className = "ws";
  app.append(root);
  document.body.append(app);
  const ws = workspaceId ? workspace : (await freshWorkspacePageLoad()).workspace;
  await ws(root, workspaceId ? { workspaceId } : undefined);
  await settle();
  return root;
}

function installWebLocks() {
  const held = new Set<string>();
  const queues = new Map<string, (() => void)[]>();
  const locks = {
    request(name: string, optsOrCb: any, maybeCb?: any): Promise<any> {
      const opts = typeof optsOrCb === "function" ? {} : (optsOrCb ?? {});
      const cb = typeof optsOrCb === "function" ? optsOrCb : maybeCb;
      if (opts.ifAvailable) {
        if (held.has(name)) {
          return Promise.resolve().then(() => cb(null));
        }
        held.add(name);
        return Promise.resolve()
          .then(() => cb({ name, mode: "exclusive" }))
          .finally(() => {
            held.delete(name);
            queues.get(name)?.shift()?.();
          });
      }
      return new Promise<void>((grant) => {
        if (!held.has(name)) {
          held.add(name);
          grant();
          return;
        }
        if (!queues.has(name)) queues.set(name, []);
        queues.get(name)!.push(() => {
          held.add(name);
          grant();
        });
      })
        .then(() => cb({ name, mode: "exclusive" }))
        .finally(() => {
          held.delete(name);
          queues.get(name)?.shift()?.();
        });
    },
  };
  Object.defineProperty(navigator, "locks", { configurable: true, writable: true, value: locks });
}

async function openSingle(url: string, originWorkspaceId?: string) {
  history.replaceState(null, "", url);
  const root = document.createElement("main");
  const extra = document.createElement("span");
  document.body.append(extra, root);
  await singlePanel(root, panelOf(location.pathname)!, extra, originWorkspaceId ? { originWorkspaceId } : undefined);
  await settle();
  return { root, extra };
}

const said = (root: HTMLElement) => root.querySelector(".ws-lsay")?.textContent ?? "";
const nameShown = (root: HTMLElement) => root.querySelector(".ws-lname")?.textContent ?? "";

beforeEach(() => {
  setBusFactory(null);
  installWebLocks();
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
  Object.defineProperty(navigator, "locks", { configurable: true, writable: true, value: undefined });
  document.body.replaceChildren();
  localStorage.clear();
  sessionStorage.clear();
  setBusFactory(null);
  window.name = "";
  history.replaceState(null, "", "/");
});

describe("drag-to-dock: split, join tabs, Esc cancel, minW/TRACKS_MAX, and pop-out", () => {
  it("shows explicit text labels on all 5 drop zones, ignores < 6 px movement, cancels on Esc with zero mutation, and joins tabs on JOIN TABS", async () => {
    server();
    const root = await openWs("/?layout=WATCHLISTS");
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    expect(panels.length).toBe(3);

    const newsStrip = panels[2].querySelector(".wp-strip") as HTMLElement;
    const h2 = newsStrip.querySelector("h2") as HTMLElement;

    h2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 100, clientY: 100 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 103, clientY: 102 }));
    expect(root.querySelector(".ws-dock-zones")).toBeNull();
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 103, clientY: 102 }));

    h2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 100, clientY: 100 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 120, clientY: 100 }));
    expect(document.querySelector(".ws-pop-strip")?.textContent).toContain("POP OUT TO WINDOW");
    expect(root.querySelectorAll(".ws-dz").length).toBe(0);
    panels[1].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 250, clientY: 200 }));
    const chartZones = [...panels[1].querySelectorAll(".ws-dz")].map((z) => z.textContent);
    expect(chartZones).toEqual(["TOP", "BOTTOM", "LEFT", "RIGHT", "TABS"]);
    expect(panels[0].querySelectorAll(".ws-dz").length).toBe(0);
    expect(panels[2].querySelectorAll(".ws-dz").length).toBe(0);
    expect(root.querySelectorAll(".ws-dock-zones").length).toBe(1);

    window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(root.querySelector(".ws-dock-zones")).toBeNull();
    expect(document.querySelector(".ws-pop-strip")).toBeNull();
    expect(nameShown(root)).toBe("WATCHLISTS");
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(3);

    h2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 100, clientY: 100 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 120, clientY: 100 }));
    panels[1].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 250, clientY: 200 }));
    const joinZone = panels[1].querySelector('[data-dock-zone="center"]') as HTMLElement;
    joinZone.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 250, clientY: 200 }));
    expect(joinZone.classList.contains("on")).toBe(true);
    joinZone.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 250, clientY: 200 }));
    await settle();

    const after = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    expect(after.length).toBe(2);
    expect(after[1].querySelectorAll("button.wp-tab").length).toBe(2);
    expect(nameShown(root)).toBe("WATCHLISTS •");
  });

  it("splits Left/Right/Top/Bottom cleanly and refuses when minW/minH or TRACKS_MAX would be exceeded with zero mutation", async () => {
    const sixCols = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr", "1fr"],
      areas: [
        ...[1, 2, 3, 4, 5, 6].map((c) => ({
          id: `a${c}`,
          col: c,
          row: 1,
          active: 0,
          tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: "SPY" } }],
        })),
        { id: "a7", col: 1, row: 2, colSpan: 6, active: 0, tabs: [{ id: "t1", panel: "news", link: "1", state: {} }] },
      ],
    };
    server([["SixCols", sixCols]]);
    const root = await openWs("/?layout=SixCols");
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    expect(panels.length).toBe(7);

    const newsH2 = panels[6].querySelector(".wp-strip h2") as HTMLElement;
    newsH2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 50, clientY: 50 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    panels[0].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    const rightZone = panels[0].querySelector('[data-dock-zone="right"]') as HTMLElement;
    rightZone.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 80, clientY: 50 }));
    await settle();
    expect(said(root)).toContain("At most 6 columns");
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(7);
    expect(nameShown(root)).toBe("SixCols");

    vi.spyOn(panels[0], "getBoundingClientRect").mockReturnValue({ x: 0, y: 0, left: 0, top: 0, right: 200, bottom: 80, width: 200, height: 80, toJSON: () => ({}) } as DOMRect);
    newsH2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 50, clientY: 50 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    panels[0].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    const bottomZoneNarrow = panels[0].querySelector('[data-dock-zone="bottom"]') as HTMLElement;
    bottomZoneNarrow.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 80, clientY: 50 }));
    await settle();
    expect(said(root)).toContain("Not enough room to split");
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(7);
    expect(nameShown(root)).toBe("SixCols");

    vi.spyOn(panels[0], "getBoundingClientRect").mockReturnValue({ x: 0, y: 0, left: 0, top: 0, right: 500, bottom: 700, width: 500, height: 700, toJSON: () => ({}) } as DOMRect);
    newsH2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 50, clientY: 50 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    panels[0].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    const bottomZoneOk = panels[0].querySelector('[data-dock-zone="bottom"]') as HTMLElement;
    bottomZoneOk.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 80, clientY: 50 }));
    await settle();
    expect(nameShown(root)).toBe("SixCols •");
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(7);
  });

  it("pops out via outside-viewport release (keeping 1-tab panel intact) and removes only the dragged tab from a multi-tab area", async () => {
    const multi = {
      version: 2,
      cols: ["260px", "1fr"],
      rows: ["1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        {
          id: "a2",
          col: 2,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "1", state: { symbol: "NVDA", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } },
            { id: "t2", panel: "news", link: "1", state: { filter: "fed", symbol: "NVDA" } },
          ],
        },
      ],
    };
    server([["MultiPop", multi]]);
    const opened = vi.spyOn(window, "open").mockImplementation(() => null);
    const root = await openWs("/?layout=MultiPop");
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];

    const wlH2 = panels[0].querySelector(".wp-strip h2") as HTMLElement;
    wlH2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 60, clientY: 60 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 60 }));
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: -25, clientY: 60 }));
    await settle();
    expect(opened).toHaveBeenCalledWith("/w/watchlists?list=3&link=1", "_blank", expect.stringContaining("popup,width="));
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(2);
    expect(nameShown(root)).toBe("MultiPop");

    const newsTab = panels[1].querySelectorAll("button.wp-tab")[1] as HTMLButtonElement;
    newsTab.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 200, clientY: 40 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 220, clientY: 40 }));
    const popStrip = document.querySelector(".ws-pop-strip") as HTMLElement;
    expect(popStrip).not.toBeNull();
    popStrip.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 220, clientY: 10 }));
    await settle();
    expect(opened).toHaveBeenLastCalledWith("/w/news?filter=fed&symbol=NVDA&link=1", "_blank", expect.stringContaining("popup,width="));
    expect(panels[1].querySelector(".wp-tabs")).toBeNull();
    expect(nameShown(root)).toBe("MultiPop •");
  });

  it("refuses drag while locked, while an order box is open, or while typing in an input", async () => {
    const lockedDoc = { ...BUILT_INS.WATCHLISTS, version: 2, locked: true };
    server([["LockedLay", lockedDoc]]);
    const root = await openWs("/?layout=LockedLay");
    const h2 = root.querySelector(".wp-strip h2") as HTMLElement;
    h2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 50, clientY: 50 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 70, clientY: 50 }));
    expect(root.querySelector(".ws-dock-zones")).toBeNull();
    expect(said(root)).toBe("Layout is locked: unlock to change panels.");

    document.body.replaceChildren();
    const root2 = await openWs("/?layout=TRADE");
    const symInput = root2.querySelector("form.cv-sym input") as HTMLInputElement;
    symInput.focus();
    symInput.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 50, clientY: 50 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    expect(root2.querySelector(".ws-dock-zones")).toBeNull();
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 80, clientY: 50 }));

    const tradeH2 = root2.querySelector(".area-watch .wp-strip h2") as HTMLElement;
    (root2.querySelector("section.area-chart a.buy") as HTMLAnchorElement).click();
    await settle();
    tradeH2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 50, clientY: 50 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 80, clientY: 50 }));
    expect(root2.querySelector(".ws-dock-zones")).toBeNull();
    expect(said(root2)).toBe("An order box is open: close it first.");
  });
});

describe("drag-to-dock overlay cleanup", () => {
  async function startDrag() {
    server();
    const root = await openWs("/?layout=WATCHLISTS");
    const panels = [...root.querySelectorAll(".ws-grid > section.wpanel")] as HTMLElement[];
    const h2 = panels[2].querySelector(".wp-strip h2") as HTMLElement;
    h2.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, clientX: 100, clientY: 100 }));
    window.dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 120, clientY: 100 }));
    panels[1].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 250, clientY: 200 }));
    expect(root.querySelectorAll(".ws-dz").length).toBeGreaterThan(0);
    expect(document.querySelector(".ws-pop-strip")).not.toBeNull();
    return { root, panels, h2 };
  }
  const clean = (root: HTMLElement) => {
    expect(root.querySelector(".ws-dock-zones")).toBeNull();
    expect(document.querySelector(".ws-pop-strip")).toBeNull();
    expect(root.querySelector(".ws-grid")!.classList.contains("ws-dragging")).toBe(false);
    expect(root.querySelectorAll(".ws-grid > section.wpanel").length).toBe(3);
    expect(nameShown(root)).toBe("WATCHLISTS");
  };

  it("draws zones only on the panel under the pointer and moves them with it", async () => {
    const { root, panels } = await startDrag();
    expect(panels[1].querySelectorAll(".ws-dz").length).toBe(5);
    expect(panels[0].querySelectorAll(".ws-dz").length + panels[2].querySelectorAll(".ws-dz").length).toBe(0);
    panels[0].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 10, clientY: 10 }));
    expect(panels[1].querySelectorAll(".ws-dz").length).toBe(0);
    expect(panels[0].querySelectorAll(".ws-dz").length).toBe(5);
    expect(root.querySelectorAll(".ws-dock-zones").length).toBe(1);
  });

  it.each([
    ["pointercancel", () => window.dispatchEvent(new Event("pointercancel"))],
    ["blur", () => window.dispatchEvent(new Event("blur"))],
    ["lostpointercapture", (h2: HTMLElement) => h2.dispatchEvent(new Event("lostpointercapture", { bubbles: true }))],
    ["pointerup", () => window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 10, clientY: 10 }))],
    ["Escape", () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }))],
    [
      "visibilitychange",
      () => {
        Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
        document.dispatchEvent(new Event("visibilitychange"));
        delete (document as any).visibilityState;
      },
    ],
  ])("clears overlay and drag state on %s with no layout change", async (_n, fire) => {
    const { root, h2 } = await startDrag();
    fire(h2);
    clean(root);
  });

  it("clears by itself 3 s after the last pointermove when pointerup never arrives, with no layout change", async () => {
    const { root, panels } = await startDrag();
    vi.useFakeTimers();
    panels[1].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 251, clientY: 201 }));
    vi.advanceTimersByTime(2900);
    panels[1].dispatchEvent(new MouseEvent("pointermove", { bubbles: true, clientX: 252, clientY: 201 }));
    vi.advanceTimersByTime(2900);
    expect(root.querySelector(".ws-dock-zones")).not.toBeNull();
    vi.advanceTimersByTime(200);
    clean(root);
    window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 250, clientY: 200 }));
    await vi.advanceTimersByTimeAsync(10);
    clean(root);
  });
});

describe("Dock back (/w/... single-panel window -> F1 workspace)", () => {
  it("posts on bus('jz.dock'), adds panel into open F1 workspace, marks dirty, acks, and closes popped-out window", async () => {
    server();
    const h = hub();
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    const wsRoot = await openWs("/?layout=WATCHLISTS");
    const childWin = { name: "" };
    const popSpy = vi.spyOn(window, "open").mockImplementation(() => childWin as any);
    const popUrl = "/w/chart?symbol=AMD&range=5D&size=5m&type=line&ind=rsi&ext=0&link=2";
    openWindow(popUrl, wsRoot.dataset.workspaceId);
    expect(popSpy).toHaveBeenCalledWith(popUrl, "_blank", expect.stringContaining("popup,width="));
    expect(childWin.name.startsWith(DOCK_HANDOFF_PREFIX)).toBe(true);
    window.name = childWin.name;
    const single = await openSingle(popUrl);
    expect(window.name).toBe("");
    expect(location.pathname + location.search).toBe(popUrl);
    expect((history.state as any)?.dockOrigin).toBe(wsRoot.dataset.workspaceId);

    const dockBtn = single.extra.querySelector("button.dock-back") as HTMLButtonElement;
    expect(dockBtn?.textContent).toBe("Dock back");
    dockBtn.click();
    await settle();

    expect(h.posted.filter((p) => p.name === "jz.dock").map((p) => p.m.type)).toEqual(["dock-back", "dock-ack"]);
    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(nameShown(wsRoot)).toBe("WATCHLISTS •");
    const a1 = wsRoot.querySelector('[data-area="a1"]') as HTMLElement;
    expect(a1.querySelectorAll("button.wp-tab").length).toBe(2);
    expect(a1.querySelector("#wp-chart, [id^='wp-chart']")?.textContent).toContain("AMD");
  });

  it("stays open with one plain line when no origin F1 workspace answers within DOCK_TTL_MS (2 s), or when F1 is locked, has an open order box, or is over budget", async () => {
    server();
    hub();
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    const lonely = await openSingle("/w/news?filter=fed&symbol=NVDA", "closed-origin-ws-id");
    const lonelyBtn = lonely.extra.querySelector("button.dock-back") as HTMLButtonElement;
    vi.useFakeTimers();
    lonelyBtn.click();
    await vi.advanceTimersByTimeAsync(DOCK_TTL_MS + 50);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(lonely.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);
    vi.useRealTimers();
    lonely.root.remove();
    lonely.extra.remove();

    const unowned = await openSingle("/w/news?filter=fed&symbol=NVDA");
    (unowned.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(unowned.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);
    unowned.root.remove();
    unowned.extra.remove();

    server([["LockedWs", { ...BUILT_INS.WATCHLISTS, version: 2, locked: true }]]);
    hub();
    const wsLocked = await openWs("/?layout=LockedWs");
    const single2 = await openSingle("/w/news?symbol=QQQ", wsLocked.dataset.workspaceId);
    (single2.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single2.extra.querySelector(".dock-say")?.textContent).toBe("Layout is locked: unlock to change panels.");

    document.body.replaceChildren();
    server();
    hub();
    const ws3 = await openWs("/?layout=TRADE");
    (ws3.querySelector("section.area-chart a.buy") as HTMLAnchorElement).click();
    await settle();
    const single3 = await openSingle("/w/news?symbol=SPY", ws3.dataset.workspaceId);
    (single3.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single3.extra.querySelector(".dock-say")?.textContent).toBe("An order box is open: close it first.");

    document.body.replaceChildren();
    const fifteenCharts = {
      version: 2,
      cols: ["1fr", "1fr", "1fr", "1fr", "1fr"],
      rows: ["1fr", "1fr", "1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, active: 0, tabs: [{ id: "t1", panel: "books", link: "desk", state: {} }] },
        ...Array.from({ length: 14 }, (_, i) => ({
          id: `a${i + 2}`,
          col: ((i + 1) % 5) + 1,
          row: Math.floor((i + 1) / 5) + 1,
          active: 0,
          tabs: [{ id: "t1", panel: "chart", link: "none", state: { symbol: `SYM${String.fromCharCode(65 + i)}` } }],
        })),
      ],
    };
    server([["FullIbkr", fifteenCharts]]);
    hub();
    const wsFull = await openWs("/?layout=FullIbkr");
    const single4 = await openSingle("/w/chart?symbol=NVDA", wsFull.dataset.workspaceId);
    (single4.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single4.extra.querySelector(".dock-say")?.textContent).toBe("IBKR budget full (33 / 30 reads/min): pause or close a panel first.");
  });

  it("keeps popped-out window open with ok:false reason when mountAreaActive or addTab fails during Dock back", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    server();
    const h1 = hub();
    const ws1 = await openWs("/?layout=WATCHLISTS");
    const singleNews = await openSingle("/w/news?symbol=QQQ", ws1.dataset.workspaceId);
    ws1.remove();
    (singleNews.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    const ack1 = h1.posted.find((p) => p.name === "jz.dock" && p.m.type === "dock-ack")?.m;
    expect(ack1?.ok).toBe(false);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(singleNews.extra.querySelector(".dock-say")?.textContent).toContain("Workspace changed");

    document.body.replaceChildren();
    server();
    const h2 = hub();
    const ws2 = await openWs("/?layout=TRADE");
    const singleChart = await openSingle("/w/chart?symbol=AMD", ws2.dataset.workspaceId);
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    server([], {
      "/api/schwab/chart": async () => {
        await gate;
        return { signed_in: false, offers: [], words: null };
      },
    });

    (singleChart.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await Promise.resolve();
    (ws2.querySelector("section.area-chart a.buy") as HTMLAnchorElement).click();
    await Promise.resolve();
    release();
    await settle();

    const ack2 = h2.posted.find((p) => p.name === "jz.dock" && p.m.type === "dock-ack")?.m;
    expect(ack2?.ok).toBe(false);
    expect(ack2?.reason).toBe("An order box is open: close it first.");
    expect(closeSpy).not.toHaveBeenCalled();
    expect(singleChart.extra.querySelector(".dock-say")?.textContent).toBe("An order box is open: close it first.");
    expect(ws2.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);
  });

  it("ignores forged dock-ack messages, drops late and duplicate dock-back requests, and applies dock-back in only one of two open F1 windows", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    server();
    const h1 = hub();
    const wsA = await openWs("/?layout=WATCHLISTS");
    const wsAId = wsA.dataset.workspaceId!;
    expect(wsAId.length).toBeGreaterThanOrEqual(16);
    const singleA = await openSingle("/w/chart?symbol=AMD", wsAId);

    bus(DOCK_BUS).post({ type: "dock-ack", id: "unsolicited-id-1234", to: "someone", workspaceId: wsAId, ts: Date.now(), ok: true });
    expect(closeSpy).not.toHaveBeenCalled();

    let releaseMount!: () => void;
    const mountGate = new Promise<void>((r) => (releaseMount = r));
    server([], {
      "/api/schwab/chart": async () => {
        await mountGate;
        return { signed_in: false, offers: [], words: null };
      },
    });
    (singleA.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    const sentReq = h1.posted.find((p) => p.name === "jz.dock" && p.m.type === "dock-back")!.m;
    expect(typeof sentReq.id).toBe("string");
    expect(sentReq.id.length).toBeGreaterThanOrEqual(16);
    expect(sentReq.target).toBe(wsAId);
    expect(typeof sentReq.ts).toBe("number");

    bus(DOCK_BUS).post({ type: "dock-ack", id: "wrong-id-99999999", to: sentReq.from, workspaceId: wsAId, ts: Date.now(), ok: true });
    bus(DOCK_BUS).post({ type: "dock-ack", id: sentReq.id, to: "other-window", workspaceId: wsAId, ts: Date.now(), ok: true });
    bus(DOCK_BUS).post({ type: "dock-ack", id: sentReq.id, to: sentReq.from, workspaceId: "spoofed-ws-id", ts: Date.now(), ok: true });
    bus(DOCK_BUS).post({ type: "dock-ack", id: sentReq.id, to: sentReq.from, workspaceId: wsAId, ts: Date.now() - DOCK_TTL_MS - 500, ok: true });
    expect(closeSpy).not.toHaveBeenCalled();

    releaseMount();
    await settle();
    expect(closeSpy).toHaveBeenCalledTimes(1);
    bus(DOCK_BUS).post({ type: "dock-ack", id: sentReq.id, to: sentReq.from, workspaceId: wsAId, ts: Date.now(), ok: true });
    expect(closeSpy).toHaveBeenCalledTimes(1);

    document.body.replaceChildren();
    closeSpy.mockClear();
    server();
    const h2 = hub();
    const wsLate = await openWs("/?layout=WATCHLISTS");
    bus(DOCK_BUS).post({
      type: "dock-back",
      id: "late-request-00001111",
      from: "pop-1",
      target: wsLate.dataset.workspaceId,
      ts: Date.now() - DOCK_TTL_MS - 500,
      ttl: DOCK_TTL_MS,
      panel: "chart",
      link: "1",
      state: { symbol: "MSFT" },
    });
    await settle();
    expect(h2.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack")).toEqual([]);
    expect(nameShown(wsLate)).toBe("WATCHLISTS");
    expect(wsLate.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);

    const dupMsg = {
      type: "dock-back",
      id: "dup-request-22223333",
      from: "pop-2",
      target: wsLate.dataset.workspaceId,
      ts: Date.now(),
      ttl: DOCK_TTL_MS,
      panel: "chart",
      link: "1",
      state: { symbol: "QQQ" },
    };
    bus(DOCK_BUS).post(dupMsg);
    bus(DOCK_BUS).post(dupMsg);
    await settle();
    expect(h2.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack").length).toBe(1);
    expect(wsLate.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);

    document.body.replaceChildren();
    closeSpy.mockClear();
    server();
    const h3 = hub();
    const openedWins: { url: string; name: string }[] = [];
    vi.spyOn(window, "open").mockImplementation((u) => {
      const handle = { url: String(u), name: "" };
      openedWins.push(handle);
      return handle as any;
    });
    const f1First = await openWs("/?layout=WATCHLISTS");
    const f1FirstId = f1First.dataset.workspaceId!;
    (f1First.querySelector("section.area-chart .pop-out") as HTMLButtonElement).click();
    const poppedChartUrl = openedWins[0].url;
    expect(poppedChartUrl).not.toContain(f1FirstId);
    window.name = openedWins[0].name;
    const singleFromFirst = await openSingle(poppedChartUrl);

    const f1Second = await openWs("/?layout=TRADE");
    expect(f1Second.dataset.workspaceId).not.toBe(f1FirstId);
    f1Second.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));

    const realNow = Date.now;
    const baseNow = realNow();
    vi.spyOn(Date, "now").mockImplementation(() => baseNow + 120_000);
    (singleFromFirst.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    vi.spyOn(Date, "now").mockImplementation(realNow);

    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(nameShown(f1First)).toBe("WATCHLISTS •");
    expect(nameShown(f1Second)).toBe("TRADE");
    expect(f1Second.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);

    const acksBeforeWildcard = h3.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack").length;
    bus(DOCK_BUS).post({
      type: "dock-back",
      id: "wildcard-req-44445555",
      from: "pop-3",
      target: "*",
      ts: Date.now(),
      ttl: DOCK_TTL_MS,
      panel: "chart",
      link: "1",
      state: { symbol: "META" },
    });
    await settle();
    expect(h3.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack").length).toBe(acksBeforeWildcard);
    expect(nameShown(f1Second)).toBe("TRADE");

    const singleOrphan = await openSingle("/w/chart?symbol=AAPL", f1FirstId);
    f1First.remove();
    window.dispatchEvent(new Event("resize"));
    const f1Reopened = await openWs("/?layout=WATCHLISTS");
    expect(f1Reopened.dataset.workspaceId).not.toBe(f1FirstId);

    closeSpy.mockClear();
    vi.useFakeTimers();
    (singleOrphan.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await vi.advanceTimersByTimeAsync(DOCK_TTL_MS + 50);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(singleOrphan.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);
    expect(nameShown(f1Second)).toBe("TRADE");
    expect(nameShown(f1Reopened)).toBe("WATCHLISTS");
    vi.useRealTimers();
  });

  it("restores full area and mirror state when existing-panel or 1-tab Dock back fails so reconcileArea leaves state unchanged", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    const myWatch = {
      version: 2,
      cols: ["220px", "1fr"],
      rows: ["1fr", "1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, rowSpan: 2, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } }] },
        { id: "a3", col: 2, row: 2, active: 0, tabs: [{ id: "t1", panel: "news", link: "1", state: { filter: "fed", symbol: "SPY" } }] },
      ],
    };
    const srv1 = server([["MyWatch", myWatch]]);
    const h1 = hub();
    const ws1 = await openWs("/?layout=MyWatch");
    const singleNews = await openSingle("/w/news?filter=mine&symbol=QQQ&link=3", ws1.dataset.workspaceId);

    ws1.querySelector('[data-area="a3"]')!.remove();
    (singleNews.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();

    const ack1 = h1.posted.find((p) => p.name === "jz.dock" && p.m.type === "dock-ack")?.m;
    expect(ack1?.ok).toBe(false);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(nameShown(ws1)).toBe("MyWatch");

    ([...ws1.querySelectorAll<HTMLButtonElement>(".ws-layout button")].find((b) => b.textContent === "Save")!).click();
    await settle();
    const savedDoc1 = srv1.kept.get("MyWatch") as LayoutDoc;
    const savedA3 = reconcileArea(savedDoc1.areas[2]);
    expect(savedA3.panel).toBe("news");
    expect(savedA3.link).toBe("1");
    expect(savedA3.state).toEqual({ filter: "fed", symbol: "SPY" });
    expect(savedA3.tabs).toEqual([{ id: "t1", panel: "news", link: "1", state: { filter: "fed", symbol: "SPY" } }]);

    document.body.replaceChildren();
    const multiNews = {
      version: 2,
      cols: ["1fr"],
      rows: ["1fr"],
      areas: [
        {
          id: "a1",
          col: 1,
          row: 1,
          active: 0,
          tabs: [
            { id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } },
            { id: "t2", panel: "news", link: "2", state: { filter: "fed", symbol: "NVDA" } },
          ],
        },
      ],
    };
    const srv2 = server([["MultiNews", multiNews]]);
    hub();
    const ws2 = await openWs("/?layout=MultiNews");
    const singleNews2 = await openSingle("/w/news?filter=mine&symbol=QQQ&link=3", ws2.dataset.workspaceId);
    ws2.querySelector('[data-area="a1"]')!.remove();
    (singleNews2.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();

    expect(nameShown(ws2)).toBe("MultiNews");
    ([...ws2.querySelectorAll<HTMLButtonElement>(".ws-layout button")].find((b) => b.textContent === "Save")!).click();
    await settle();
    const savedDoc2 = srv2.kept.get("MultiNews") as LayoutDoc;
    const savedMultiA1 = reconcileArea(savedDoc2.areas[0]);
    expect(savedMultiA1.active).toBe(0);
    expect(savedMultiA1.panel).toBe("chart");
    expect(savedMultiA1.link).toBe("1");
    expect(savedMultiA1.state.symbol).toBe("SPY");
    expect(savedMultiA1.tabs[1]).toEqual({ id: "t2", panel: "news", link: "2", state: { filter: "fed", symbol: "NVDA" } });
  });

  it("claims exclusively via navigator.locks across duplicated F1 tabs sharing one workspace id and disables Dock back without navigator.locks", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    server();
    const h1 = hub();
    const dupId = "duplicated-f1-ws-00001111";
    const tab1 = await openWs("/?layout=WATCHLISTS", dupId);
    const tab2 = await openWs("/?layout=WATCHLISTS", dupId);
    expect(tab1.dataset.workspaceId).toBe(dupId);
    expect(tab2.dataset.workspaceId).toBe(dupId);

    const single = await openSingle("/w/chart?symbol=AMD", dupId);
    (single.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();

    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(h1.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack").length).toBe(1);
    const tab1Count = tab1.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length ?? 0;
    const tab2Count = tab2.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length ?? 0;
    expect([tab1Count, tab2Count].sort()).toEqual([0, 2]);
    expect([nameShown(tab1), nameShown(tab2)].sort()).toEqual(["WATCHLISTS", "WATCHLISTS •"]);
    expect(localStorage.getItem("jz.dock.claims")).toBeNull();

    document.body.replaceChildren();
    closeSpy.mockClear();
    Object.defineProperty(navigator, "locks", { configurable: true, writable: true, value: undefined });
    expect(await claimDockRequest("no-locks-req-12345678")).toBe(false);
    expect(localStorage.getItem("jz.dock.claims")).toBeNull();

    server();
    const h2 = hub();
    const wsNoLocks = await openWs("/?layout=WATCHLISTS");
    const singleNoLocks = await openSingle("/w/news?symbol=QQQ", wsNoLocks.dataset.workspaceId);
    const btnNoLocks = singleNoLocks.extra.querySelector("button.dock-back") as HTMLButtonElement;
    expect(btnNoLocks.disabled).toBe(true);
    expect(singleNoLocks.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_NO_LOCKS_WORDS);

    bus(DOCK_BUS).post({
      type: "dock-back",
      id: "forged-without-locks-9999",
      from: "pop-x",
      target: wsNoLocks.dataset.workspaceId,
      ts: Date.now(),
      ttl: DOCK_TTL_MS,
      panel: "chart",
      link: "1",
      state: { symbol: "MSFT" },
    });
    await settle();
    expect(h2.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack")).toEqual([]);
    expect(nameShown(wsNoLocks)).toBe("WATCHLISTS");
    expect(localStorage.getItem("jz.dock.claims")).toBeNull();
  });

  it("enforces one shared 2 s DOCK_TTL_MS deadline on both sides, rolls back gated mounts over the deadline, keeps pop-out open, and avoids duplicates on retry", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    server();
    const hSlow = hub();
    const wsSlow = await openWs("/?layout=WATCHLISTS");
    const singleSlow = await openSingle("/w/chart?symbol=NVDA", wsSlow.dataset.workspaceId);

    let release1200!: () => void;
    const gate1200 = new Promise<void>((r) => (release1200 = r));
    server([], {
      "/api/schwab/chart": async () => {
        await gate1200;
        return { signed_in: false, offers: [], words: null };
      },
    });

    vi.useFakeTimers();
    (singleSlow.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await vi.advanceTimersByTimeAsync(1_200);
    expect(singleSlow.extra.querySelector(".dock-say")?.textContent).toBe("");
    release1200();
    await vi.advanceTimersByTimeAsync(50);
    vi.useRealTimers();
    await settle();

    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(hSlow.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack" && p.m.ok === true).length).toBe(1);
    expect(wsSlow.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);

    document.body.replaceChildren();
    closeSpy.mockClear();
    const myWatch = {
      version: 2,
      cols: ["220px", "1fr"],
      rows: ["1fr", "1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, rowSpan: 2, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } }] },
        { id: "a3", col: 2, row: 2, active: 0, tabs: [{ id: "t1", panel: "news", link: "1", state: { filter: "fed", symbol: "SPY" } }] },
      ],
    };
    const srv = server([["MyWatch", myWatch]]);
    const hGate = hub();
    const wsGate = await openWs("/?layout=MyWatch");
    const singleGate = await openSingle("/w/chart?symbol=AMD&link=2", wsGate.dataset.workspaceId);

    let releaseLate!: () => void;
    const lateGate = new Promise<void>((r) => (releaseLate = r));
    let gateNext = true;
    const srv2 = server([["MyWatch", myWatch]], {
      "/api/schwab/chart": async () => {
        if (gateNext) await lateGate;
        return { signed_in: false, offers: [], words: null };
      },
    });

    vi.useFakeTimers();
    const dockBtn = singleGate.extra.querySelector("button.dock-back") as HTMLButtonElement;
    dockBtn.click();

    await vi.advanceTimersByTimeAsync(DOCK_TTL_MS + 50);

    expect(closeSpy).not.toHaveBeenCalled();
    expect(singleGate.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);
    expect(nameShown(wsGate)).toBe("MyWatch");
    expect(wsGate.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);
    expect(hGate.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack")).toEqual([]);

    vi.useRealTimers();
    gateNext = false;
    dockBtn.click();
    await settle();

    releaseLate();
    await settle();

    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(hGate.posted.filter((p) => p.name === "jz.dock" && p.m.type === "dock-ack").length).toBe(1);
    expect(hGate.posted.find((p) => p.name === "jz.dock" && p.m.type === "dock-ack")?.m.ok).toBe(true);
    expect(nameShown(wsGate)).toBe("MyWatch •");
    const a1Tabs = wsGate.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab") ?? [];
    expect(a1Tabs.length).toBe(2);

    ([...wsGate.querySelectorAll<HTMLButtonElement>(".ws-layout button")].find((b) => b.textContent === "Save")!).click();
    await settle();
    const savedDoc = srv2.kept.get("MyWatch") as LayoutDoc;
    expect(savedDoc.areas[0].tabs.map((t) => [t.panel, t.state.symbol ?? t.state.list])).toEqual([
      ["watchlist", 3],
      ["chart", "AMD"],
    ]);
    void srv;
  });

  it("splits 1.5 s workspace commit cutoff from 2 s requester listen window and re-acks committed op id on retry without remounting", async () => {
    expect(DOCK_COMMIT_MS).toBe(1_500);
    expect(DOCK_TTL_MS).toBe(2_000);
    expect(DOCK_COMMITTED_CAP).toBe(50);

    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});

    function delayedAckHub(getAckDelayMs: () => number) {
      const subs = new Map<string, Set<(m: any) => void>>();
      const posted: { name: string; m: any }[] = [];
      setBusFactory((name) => ({
        post: (m: any) => {
          posted.push({ name, m });
          const delay = name === DOCK_BUS && m?.type === "dock-ack" ? getAckDelayMs() : 0;
          if (delay > 0) {
            setTimeout(() => {
              for (const fn of [...(subs.get(name) ?? [])]) fn(m);
            }, delay);
          } else {
            for (const fn of [...(subs.get(name) ?? [])]) fn(m);
          }
        },
        on: (fn) => {
          if (!subs.has(name)) subs.set(name, new Set());
          subs.get(name)!.add(fn);
          return () => subs.get(name)!.delete(fn);
        },
      }));
      return { posted };
    }

    server();
    let ackDelay = 500;
    const h1 = delayedAckHub(() => ackDelay);
    const ws1 = await openWs("/?layout=WATCHLISTS");
    const single1 = await openSingle("/w/chart?symbol=NVDA", ws1.dataset.workspaceId);

    let release1499!: () => void;
    const gate1499 = new Promise<void>((r) => (release1499 = r));
    server([], {
      "/api/schwab/chart": async () => {
        await gate1499;
        return { signed_in: false, offers: [], words: null };
      },
    });

    vi.useFakeTimers();
    (single1.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await vi.advanceTimersByTimeAsync(1_499);
    release1499();
    await vi.advanceTimersByTimeAsync(0);
    expect(h1.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack" && p.m.ok === true).length).toBe(1);
    expect(closeSpy).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(500);
    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(ws1.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);
    vi.useRealTimers();

    document.body.replaceChildren();
    closeSpy.mockClear();
    ackDelay = 0;
    const myWatch = {
      version: 2,
      cols: ["220px", "1fr"],
      rows: ["1fr", "1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, rowSpan: 2, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } }] },
        { id: "a3", col: 2, row: 2, active: 0, tabs: [{ id: "t1", panel: "news", link: "1", state: { filter: "fed", symbol: "SPY" } }] },
      ],
    };
    server([["MyWatch", myWatch]]);
    const h2 = delayedAckHub(() => ackDelay);
    const ws2 = await openWs("/?layout=MyWatch");
    const single2 = await openSingle("/w/chart?symbol=AMD&link=2", ws2.dataset.workspaceId);

    let release1600!: () => void;
    const gate1600 = new Promise<void>((r) => (release1600 = r));
    server([["MyWatch", myWatch]], {
      "/api/schwab/chart": async () => {
        await gate1600;
        return { signed_in: false, offers: [], words: null };
      },
    });

    vi.useFakeTimers();
    const btn2 = single2.extra.querySelector("button.dock-back") as HTMLButtonElement;
    btn2.click();
    await vi.advanceTimersByTimeAsync(1_600);
    release1600();
    await vi.advanceTimersByTimeAsync(0);

    expect(h2.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack" && p.m.ok === true)).toEqual([]);
    expect(h2.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack")).toEqual([]);
    expect(nameShown(ws2)).toBe("MyWatch");
    expect(ws2.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);
    expect(closeSpy).not.toHaveBeenCalled();

    await vi.advanceTimersByTimeAsync(450);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single2.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);
    vi.useRealTimers();

    document.body.replaceChildren();
    closeSpy.mockClear();
    ackDelay = 650;
    const srv3 = server([["MyWatch", myWatch]]);
    const h3 = delayedAckHub(() => ackDelay);
    const ws3 = await openWs("/?layout=MyWatch");
    const single3 = await openSingle("/w/chart?symbol=QQQ&link=3", ws3.dataset.workspaceId);

    let chartMountCalls = 0;
    let release1400!: () => void;
    const gate1400 = new Promise<void>((r) => (release1400 = r));
    const srv3b = server([["MyWatch", myWatch]], {
      "/api/schwab/chart": async () => {
        chartMountCalls++;
        if (chartMountCalls === 1) await gate1400;
        return { signed_in: false, offers: [], words: null };
      },
    });

    vi.useFakeTimers();
    const btn3 = single3.extra.querySelector("button.dock-back") as HTMLButtonElement;
    btn3.click();
    await vi.advanceTimersByTimeAsync(1_400);
    release1400();
    await vi.advanceTimersByTimeAsync(0);
    expect(chartMountCalls).toBe(1);
    expect(ws3.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);

    await vi.advanceTimersByTimeAsync(700);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single3.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);

    ackDelay = 0;
    vi.useRealTimers();
    btn3.click();
    await settle();

    const dockBacks = h3.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-back").map((p) => p.m);
    expect(dockBacks.length).toBe(2);
    expect(dockBacks[1].opId).toBe(dockBacks[0].opId);
    expect(dockBacks[1].id).toBe(dockBacks[0].id);
    expect(chartMountCalls).toBe(1);
    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(ws3.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);

    ([...ws3.querySelectorAll<HTMLButtonElement>(".ws-layout button")].find((b) => b.textContent === "Save")!).click();
    await settle();
    const savedDoc3 = srv3b.kept.get("MyWatch") as LayoutDoc;
    expect(savedDoc3.areas[0].tabs.map((t) => [t.panel, t.state.symbol ?? t.state.list])).toEqual([
      ["watchlist", 3],
      ["chart", "QQQ"],
    ]);
    void srv3;

    document.body.replaceChildren();
    let newsReads = 0;
    server([], {
      "/api/news": () => {
        newsReads++;
        return { items: [], sources: [], my_symbols: [] };
      },
    });
    const h4 = hub();
    const ws4 = await openWs("/?layout=WATCHLISTS");
    const ws4Id = ws4.dataset.workspaceId!;
    for (let i = 1; i <= DOCK_COMMITTED_CAP + 1; i++) {
      const opId = `committed-op-${String(i).padStart(4, "0")}`;
      bus(DOCK_BUS).post({
        type: "dock-back",
        id: opId,
        opId,
        seq: 1,
        from: "pop-cap",
        target: ws4Id,
        ts: Date.now(),
        ttl: DOCK_TTL_MS,
        commitTtl: DOCK_COMMIT_MS,
        panel: "news",
        link: "1",
        state: { filter: "fed", symbol: "SPY" },
      });
      await new Promise((r) => setTimeout(r, 2));
    }
    await settle();
    const readsAfter51 = newsReads;
    const acksBeforeReplay = h4.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack" && p.m.ok === true).length;
    expect(acksBeforeReplay).toBe(DOCK_COMMITTED_CAP + 1);

    bus(DOCK_BUS).post({
      type: "dock-back",
      id: "committed-op-0002",
      opId: "committed-op-0002",
      seq: 2,
      from: "pop-cap",
      target: ws4Id,
      ts: Date.now(),
      ttl: DOCK_TTL_MS,
      commitTtl: DOCK_COMMIT_MS,
      panel: "news",
      link: "1",
      state: { filter: "fed", symbol: "SPY" },
    });
    await settle();
    expect(newsReads).toBe(readsAfter51);
    expect(h4.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack" && p.m.ok === true).length).toBe(acksBeforeReplay + 1);

    bus(DOCK_BUS).post({
      type: "dock-back",
      id: "committed-op-0001",
      opId: "committed-op-0001",
      seq: 2,
      from: "pop-cap",
      target: ws4Id,
      ts: Date.now(),
      ttl: DOCK_TTL_MS,
      commitTtl: DOCK_COMMIT_MS,
      panel: "news",
      link: "1",
      state: { filter: "fed", symbol: "QQQ" },
    });
    await settle();
    expect(newsReads).toBe(readsAfter51 + 1);
  });

  it("matches origin handoff by per-window random nonce so identical pop-out URLs never swap origins and expiry/overflow fail safe", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});
    server();
    hub();

    const openedHandles: { url: string; name: string }[] = [];
    vi.spyOn(window, "open").mockImplementation((u) => {
      const handle = { url: String(u), name: "" };
      openedHandles.push(handle);
      return handle as any;
    });

    const wsA = await openWs("/?layout=WATCHLISTS");
    const wsB = await openWs("/?layout=TRADE");
    const wsAId = wsA.dataset.workspaceId!;
    const wsBId = wsB.dataset.workspaceId!;
    expect(wsAId).not.toBe(wsBId);

    const sameUrl = "/w/chart?symbol=SPY&range=1Y&size=1D&type=candles&ind=volume&ext=0";
    openWindow(sameUrl, wsAId);
    openWindow(sameUrl, wsBId);
    expect(openedHandles.length).toBe(2);
    expect(openedHandles[0].url).toBe(sameUrl);
    expect(openedHandles[1].url).toBe(sameUrl);
    expect(openedHandles[0].name.startsWith(DOCK_HANDOFF_PREFIX)).toBe(true);
    expect(openedHandles[1].name.startsWith(DOCK_HANDOFF_PREFIX)).toBe(true);
    expect(openedHandles[0].name).not.toBe(openedHandles[1].name);

    window.name = "";
    const unownedSameUrl = await openSingle(sameUrl);
    (unownedSameUrl.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(unownedSameUrl.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);

    window.name = openedHandles[1].name;
    const singleFromB = await openSingle(sameUrl);
    expect((history.state as any)?.dockOrigin).toBe(wsBId);
    (singleFromB.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(nameShown(wsB)).toBe("TRADE •");
    expect(nameShown(wsA)).toBe("WATCHLISTS");

    window.name = openedHandles[0].name;
    const singleFromA = await openSingle(sameUrl);
    expect((history.state as any)?.dockOrigin).toBe(wsAId);
    (singleFromA.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await settle();
    expect(closeSpy).toHaveBeenCalledTimes(2);
    expect(nameShown(wsA)).toBe("WATCHLISTS •");

    history.replaceState(null, "", sameUrl);
    expect(consumeDockOrigin(sameUrl, Date.now(), openedHandles[0].name)).toBeNull();

    openedHandles.length = 0;
    closeSpy.mockClear();
    const realNow = Date.now;
    const t0 = realNow();
    vi.spyOn(Date, "now").mockImplementation(() => t0);
    openWindow("/w/books", wsAId);
    const expiredNonce = openedHandles[0].name;

    vi.spyOn(Date, "now").mockImplementation(() => t0 + DOCK_ORIGIN_HANDOFF_MS + 1);
    window.name = expiredNonce;
    const expiredSingle = await openSingle("/w/books");
    vi.spyOn(Date, "now").mockImplementation(realNow);

    expect((history.state as any)?.dockOrigin).toBeUndefined();
    (expiredSingle.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(expiredSingle.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);

    openedHandles.length = 0;
    for (let i = 0; i < DOCK_ORIGIN_MAX + 2; i++) {
      openWindow("/w/orders", i === 0 ? wsAId : wsBId);
    }
    expect(openedHandles.length).toBe(DOCK_ORIGIN_MAX + 2);
    window.name = openedHandles[0].name;
    const evictedSingle = await openSingle("/w/orders");
    expect((history.state as any)?.dockOrigin).toBeUndefined();
    (evictedSingle.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    expect(closeSpy).not.toHaveBeenCalled();
    expect(evictedSingle.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);

    history.replaceState(null, "", "/w/orders");
    expect(consumeDockOrigin("/w/orders", Date.now(), openedHandles[DOCK_ORIGIN_MAX + 1].name)).toBe(wsBId);
  });

  it("gives a duplicated F1 tab with copied history.state a different in-memory dock id and ignores the pop-out's dock request", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});
    server();
    const h = hub();

    const openedHandles: { url: string; name: string }[] = [];
    vi.spyOn(window, "open").mockImplementation((u) => {
      const handle = { url: String(u), name: "" };
      openedHandles.push(handle);
      return handle as any;
    });

    const originTab = await openWs("/?layout=WATCHLISTS");
    const originId = originTab.dataset.workspaceId!;
    expect(originId.length).toBeGreaterThanOrEqual(16);
    expect(history.state).toBeNull();
    expect(sessionStorage.length).toBe(0);
    for (let i = 0; i < localStorage.length; i++) {
      const k = localStorage.key(i)!;
      expect(localStorage.getItem(k) ?? "").not.toContain(originId);
    }

    const popUrl = "/w/chart?symbol=AMD&link=2";
    openWindow(popUrl, originId);
    window.name = openedHandles[0].name;
    const single = await openSingle(popUrl);
    expect((history.state as any)?.dockOrigin).toBe(originId);

    const copiedState = { wsDockId: originId, copiedFromOriginTab: true };
    history.replaceState(copiedState, "", "/?layout=WATCHLISTS");
    sessionStorage.setItem("wsDockId", originId);
    localStorage.setItem("wsDockId", originId);
    const dupTab = await openWs("/?layout=WATCHLISTS", undefined, { preserveHistoryState: true });
    const dupId = dupTab.dataset.workspaceId!;
    expect(dupId.length).toBeGreaterThanOrEqual(16);
    expect(dupId).not.toBe(originId);
    expect(history.state).toEqual(copiedState);

    originTab.closest("#app")!.remove();
    window.dispatchEvent(new Event("resize"));

    vi.useFakeTimers();
    (single.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await vi.advanceTimersByTimeAsync(DOCK_TTL_MS + 50);
    vi.useRealTimers();

    expect(h.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack")).toEqual([]);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(nameShown(dupTab)).toBe("WATCHLISTS");
    expect(dupTab.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);
    expect(single.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);
  });

  it("refuses Dock back after the origin F1 tab reloads with the missing-origin message and keeps the window open", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});
    server();
    const h = hub();

    const openedHandles: { url: string; name: string }[] = [];
    vi.spyOn(window, "open").mockImplementation((u) => {
      const handle = { url: String(u), name: "" };
      openedHandles.push(handle);
      return handle as any;
    });

    const originTab = await openWs("/?layout=WATCHLISTS");
    const originId = originTab.dataset.workspaceId!;

    const popUrl = "/w/chart?symbol=NVDA&link=2";
    openWindow(popUrl, originId);
    window.name = openedHandles[0].name;
    const single = await openSingle(popUrl);
    expect((history.state as any)?.dockOrigin).toBe(originId);

    originTab.closest("#app")!.remove();
    window.dispatchEvent(new Event("resize"));
    history.replaceState({ wsDockId: originId, reloaded: true }, "", "/?layout=WATCHLISTS");
    const reloadedTab = await openWs("/?layout=WATCHLISTS", undefined, { preserveHistoryState: true });
    expect(reloadedTab.dataset.workspaceId).not.toBe(originId);

    vi.useFakeTimers();
    (single.extra.querySelector("button.dock-back") as HTMLButtonElement).click();
    await vi.advanceTimersByTimeAsync(DOCK_TTL_MS + 50);
    vi.useRealTimers();

    expect(h.posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-ack")).toEqual([]);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single.extra.querySelector(".dock-say")?.textContent).toBe("Could not dock back: open the F1 workspace this came from");
    expect(nameShown(reloadedTab)).toBe("WATCHLISTS");
    expect(reloadedTab.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);
  });

  it("still re-acks without mounting a second panel on late-ack plus Retry in the origin F1 tab", async () => {
    const closeSpy = vi.spyOn(window, "close").mockImplementation(() => {});
    const myWatch = {
      version: 2,
      cols: ["220px", "1fr"],
      rows: ["1fr", "1fr"],
      areas: [
        { id: "a1", col: 1, row: 1, rowSpan: 2, active: 0, tabs: [{ id: "t1", panel: "watchlist", link: "1", state: { list: 3 } }] },
        { id: "a2", col: 2, row: 1, active: 0, tabs: [{ id: "t1", panel: "chart", link: "1", state: { symbol: "SPY", range: "1Y", size: "1D", type: "candles", inds: ["volume"], ext: false } }] },
        { id: "a3", col: 2, row: 2, active: 0, tabs: [{ id: "t1", panel: "news", link: "1", state: { filter: "fed", symbol: "SPY" } }] },
      ],
    };

    let ackDelay = 650;
    const subs = new Map<string, Set<(m: any) => void>>();
    const posted: { name: string; m: any }[] = [];
    setBusFactory((name) => ({
      post: (m: any) => {
        posted.push({ name, m });
        const delay = name === DOCK_BUS && m?.type === "dock-ack" ? ackDelay : 0;
        if (delay > 0) {
          setTimeout(() => {
            for (const fn of [...(subs.get(name) ?? [])]) fn(m);
          }, delay);
        } else {
          for (const fn of [...(subs.get(name) ?? [])]) fn(m);
        }
      },
      on: (fn) => {
        if (!subs.has(name)) subs.set(name, new Set());
        subs.get(name)!.add(fn);
        return () => subs.get(name)?.delete(fn);
      },
    }));

    const openedHandles: { url: string; name: string }[] = [];
    vi.spyOn(window, "open").mockImplementation((u) => {
      const handle = { url: String(u), name: "" };
      openedHandles.push(handle);
      return handle as any;
    });

    server([["MyWatch", myWatch]]);
    const originTab = await openWs("/?layout=MyWatch");
    const originId = originTab.dataset.workspaceId!;
    expect(history.state).toBeNull();

    history.replaceState({ wsDockId: originId }, "", "/?layout=MyWatch");
    const dupTab = await openWs("/?layout=MyWatch", undefined, { preserveHistoryState: true });
    expect(dupTab.dataset.workspaceId).not.toBe(originId);

    const popUrl = "/w/chart?symbol=QQQ&link=3";
    openWindow(popUrl, originId);
    window.name = openedHandles[0].name;
    const single = await openSingle(popUrl);

    let chartMountCalls = 0;
    let release1400!: () => void;
    const gate1400 = new Promise<void>((r) => (release1400 = r));
    const srv = server([["MyWatch", myWatch]], {
      "/api/schwab/chart": async () => {
        chartMountCalls++;
        if (chartMountCalls === 1) await gate1400;
        return { signed_in: false, offers: [], words: null };
      },
    });

    vi.useFakeTimers();
    const dockBtn = single.extra.querySelector("button.dock-back") as HTMLButtonElement;
    dockBtn.click();
    await vi.advanceTimersByTimeAsync(1_400);
    release1400();
    await vi.advanceTimersByTimeAsync(0);
    expect(chartMountCalls).toBe(1);
    expect(originTab.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);
    expect(dupTab.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);

    await vi.advanceTimersByTimeAsync(700);
    expect(closeSpy).not.toHaveBeenCalled();
    expect(single.extra.querySelector(".dock-say")?.textContent).toBe(DOCK_MISSING_ORIGIN_WORDS);

    ackDelay = 0;
    vi.useRealTimers();
    dockBtn.click();
    await settle();

    const dockBacks = posted.filter((p) => p.name === DOCK_BUS && p.m.type === "dock-back").map((p) => p.m);
    expect(dockBacks.length).toBe(2);
    expect(dockBacks[1].opId).toBe(dockBacks[0].opId);
    expect(chartMountCalls).toBe(1);
    expect(closeSpy).toHaveBeenCalledTimes(1);
    expect(originTab.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(2);
    expect(dupTab.querySelector('[data-area="a1"]')?.querySelectorAll("button.wp-tab").length).toBe(0);
    expect(nameShown(dupTab)).toBe("MyWatch");

    ([...originTab.querySelectorAll<HTMLButtonElement>(".ws-layout button")].find((b) => b.textContent === "Save")!).click();
    await settle();
    const savedDoc = srv.kept.get("MyWatch") as LayoutDoc;
    expect(savedDoc.areas[0].tabs.map((t) => [t.panel, t.state.symbol ?? t.state.list])).toEqual([
      ["watchlist", 3],
      ["chart", "QQQ"],
    ]);
  });
});
