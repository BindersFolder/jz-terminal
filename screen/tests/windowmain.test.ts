import { describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { openBot } from "../src/bots";
import { setBusFactory } from "../src/windows";

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};

function weekdays() {
  const out: any[] = [];
  for (let t = Date.UTC(2026, 8, 1); t <= Date.UTC(2026, 11, 4); t += 86400000) {
    const d = new Date(t);
    if (d.getUTCDay() === 0 || d.getUTCDay() === 6) continue;
    out.push({ time: d.toISOString().slice(0, 10), open: 30, high: 32, low: 29, close: 31, volume: 1000 });
  }
  return out;
}

describe("logging in across windows", () => {
  it("keeps the window's address through a log out and a login, here or in another window", async () => {
    const subs = new Set<(m: any) => void>();
    const posted: any[] = [];
    setBusFactory((name) => ({
      post: (m) => posted.push({ name, m }),
      on: (fn) => {
        if (name === "jz.session") subs.add(fn);
        return () => subs.delete(fn);
      },
    }));
    const fromOther = (kind: string) => [...subs].forEach((f) => f({ from: "another window", kind }));

    let loggedIn = false;
    const calls: string[] = [];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      calls.push(`${init.method ?? "GET"} ${path}`);
      const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
      if (path === "/api/session") return ok(loggedIn ? { logged_in: true, mode: "paper" } : { logged_in: false, may_send_secrets: true });
      if (path === "/api/login") {
        loggedIn = true;
        return ok({ ok: true });
      }
      if (!loggedIn) return new Response(JSON.stringify({ error: "log in" }), { status: 401 });
      if (path.startsWith("/api/market/bars")) return ok({ symbol: "NVDA", bars: weekdays(), src: "made-up", read_at_utc: "2026-12-01T16:00:00Z" });
      if (path.startsWith("/api/drawings")) return ok({ drawings: [], overlays: [], cap: 100 });
      if (path === "/api/live") return ok({ modes: { me: { mode: "live" }, bot1: { mode: "paper" } }, holds_login: false });
      return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
    });
    const opened = vi.spyOn(window, "open").mockImplementation(() => null);

    document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
    const URL0 = "/w/chart?symbol=NVDA&range=1Y&size=1D&type=line";
    history.replaceState(null, "", URL0);
    await import("../src/main");
    await settle();
    const app = document.getElementById("app")!;
    const here = () => location.pathname + location.search;

    const pw = app.querySelector('input[type="password"]') as HTMLInputElement;
    expect(pw).not.toBeNull();
    expect(here()).toBe(URL0);
    pw.value = "half typed";
    window.dispatchEvent(new Event("station:logged-out"));
    await settle();
    expect(app.querySelector('input[type="password"]')).toBe(pw);
    expect(pw.value).toBe("half typed");

    loggedIn = true;
    fromOther("in");
    await settle();
    const head = app.querySelector(".win-top")!;
    expect(head.querySelector(".win-name")?.textContent).toBe("Chart");
    expect(head.querySelector(".win-about")?.textContent).toBe("NVDA 1D");
    expect(app.querySelector(".news-ticker")).toBeNull();
    expect(head.querySelector(".fold .dock-back")).not.toBeNull();
    expect(app.querySelector("nav.fkeys")).toBeNull();
    expect(app.querySelector("#wp-chart")?.textContent).toBe("3 · CHART · NVDA");
    const q = new URLSearchParams(location.search);
    expect([location.pathname, q.get("symbol"), q.get("type")]).toEqual(["/w/chart", "NVDA", "line"]);
    expect(document.title).toBe("NVDA 1D · Chart · JZ Terminal");

    expect(calls).not.toContain("GET /api/live");
    const before = here();
    (app.querySelector("a.buy") as HTMLAnchorElement).click();
    await settle();
    expect(opened).not.toHaveBeenCalled();
    expect(here()).toBe(before);
    expect((app.querySelector("aside.obox") as HTMLElement).hidden).toBe(false);
    expect(app.querySelector(".ob-dest")?.textContent).toBe("Interactive Brokers · your book · LIVE (REAL MONEY)");
    expect(calls.filter((c) => c.startsWith("POST"))).toEqual([]);
    expect(calls.filter((c) => c.includes("/api/ticket"))).toEqual([]);
    (app.querySelector('button[aria-label="Close the order box"]') as HTMLButtonElement).click();

    loggedIn = false;
    fromOther("out");
    await settle();
    expect(app.querySelector('input[type="password"]')).not.toBeNull();
    expect(here()).toBe(before);

    const form = app.querySelector("form") as HTMLFormElement;
    (form.querySelector('input[type="password"]') as HTMLInputElement).value = "a long screen password";
    form.dispatchEvent(new Event("submit"));
    await settle();
    expect(posted.filter((p) => p.name === "jz.session").map((p) => p.m.kind)).toEqual(["in"]);
    expect(app.querySelector("#wp-chart")?.textContent).toBe("3 · CHART · NVDA");
    expect(here()).toBe(before);
    expect(app.querySelector("aside.obox")?.hasAttribute("hidden")).toBe(true);

    history.pushState(null, "", "/ticket?symbol=NVDA&side=BUY&w=1");
    window.dispatchEvent(new PopStateEvent("popstate"));
    await settle();
    expect(app.querySelector("nav.fkeys")).toBeNull();
    expect(app.querySelector(".win-top .win-name")?.textContent).toBe("Ticket");
    expect(app.querySelector(".win-top .live-badge")?.textContent).toContain("LIVE me");
    expect((app.querySelector('input[name="symbol"]') as HTMLInputElement).value).toBe("NVDA");

    // From the bots to one of them, in the same window.
    history.pushState(null, "", "/bots?w=1");
    window.dispatchEvent(new PopStateEvent("popstate"));
    await settle();
    openBot(7);
    await settle();
    expect(opened).not.toHaveBeenCalled();
    expect(here()).toBe("/bots?id=7&w=1");
    (app.querySelector("a.bots-back") as HTMLAnchorElement).click();
    await settle();
    expect(here()).toBe("/bots?w=1");
    setBusFactory(null);
  });
});
