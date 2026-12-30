import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { LEAVE, orderNotice, orderNotices, Owner, SIGNED_OUT_WORDS } from "../src/orderreq";
import { setBusFactory } from "../src/windows";

setBusFactory(() => ({ post: () => {}, on: () => () => {} }));

let up = true;
let signedIn = true;
let match: string[] = [];
const loads: string[] = [];
const calls: string[] = [];
const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};
const app = () => document.getElementById("app")!;
const strip = () => app().querySelector<HTMLElement>("nav.fkeys")!;
const button = (words: string, within: ParentNode = app()) => [...within.querySelectorAll("button")].find((b) => b.textContent!.trim() === words) as HTMLButtonElement;
async function goTo(path: string) {
  history.pushState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await settle();
}

beforeAll(async () => {
  localStorage.clear();
  sessionStorage.clear();
  // The window showed the phone layout, and its address was then typed over.
  sessionStorage.setItem("phone.mode", "1");
  document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
  vi.stubGlobal("matchMedia", (q: string) => ({ matches: match.some((m) => q.includes(m)), addEventListener: () => {}, removeEventListener: () => {} }));
  const real = window.location;
  vi.stubGlobal("location", new Proxy({} as any, { get: (_, k) => (k === "assign" ? (u: string) => void loads.push(u) : k === "reload" ? () => void loads.push("reload") : (real as any)[k]) }));
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    if (!up) throw new TypeError("Load failed");
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path === "/api/session") return ok(signedIn ? { logged_in: true, mode: "paper" } : { logged_in: false, may_send_secrets: true });
    if (path === "/api/ideas") return ok({ ideas: [{ id: 1, symbol: "ABCD", kind: "scan", source: "scan", title: "ABCD moved", status: "new", created_at: "2026-11-29T14:00:00Z" }] });
    return ok({ error: "no such endpoint" }, 404);
  });
  history.replaceState(null, "", "/");
  await import("../src/main");
  await settle();
});
afterAll(() => vi.unstubAllGlobals());
beforeEach(() => {
  loads.length = calls.length = 0;
  match = [];
});

describe("the full layout", () => {
  it("is what its own address opens, in a window that showed the phone layout too", async () => {
    expect(app().className).toBe("ws-app has-rail");
    expect(sessionStorage.getItem("phone.mode")).toBeNull();
    await goTo("/market");
    expect(app().className).toBe("has-rail");
  });

  it("has no Phone layout button in a desktop window, touch screen or not", async () => {
    for (const m of [[], ["pointer: coarse"], ["display-mode: standalone"]]) {
      sessionStorage.removeItem("phone.came");
      match = m;
      await goTo("/market");
      expect(button("Phone layout")).toBeUndefined();

      // Nothing in the strip but its spacer: it is not shown until the tape or a message is.
      expect(strip().querySelectorAll(":scope > :not([hidden])").length).toBe(1);
    }
  });

  it.each([
    ["the window came from the phone layout", () => sessionStorage.setItem("phone.came", "1")],
    ["it runs from the Home Screen on a touch screen", () => void (match = ["pointer: coarse", "display-mode: standalone"])],
  ])("has one when %s: it loads the phone layout for real", async (_, given) => {
    given();
    await goTo("/market");
    button("Phone layout").click();
    await settle();
    expect(loads).toEqual(["/phone"]);
    loads.length = 0;
    up = false;
    button("Phone layout").click();
    await settle();
    expect(loads).toEqual([]);
    expect(strip().textContent).toContain("Not loaded: the program did not answer.");
    up = true;
    sessionStorage.removeItem("phone.came");
  });

  it("Phone layout waits for an order on its way, and the page drawn anew says so", async () => {
    sessionStorage.setItem("phone.came", "1");
    await goTo("/market");
    const was = strip();
    window.addEventListener(LEAVE, () => void orderNotice("Tile 1 · BUY 5 ABCD:", document.createElement("p")), { once: true });
    button("Phone layout").click();
    await settle();
    expect(loads).toEqual([]);
    expect(strip()).not.toBe(was);
    expect(strip().textContent).toContain("Not loaded: an order is on its way, see its note. Other Previews are ended.");
    orderNotices()!.querySelector<HTMLButtonElement>(".order-notice button")!.click();
    sessionStorage.removeItem("phone.came");
  });

  it("Open chart on an idea opens the Desk on its symbol, whatever the Desk showed last", async () => {
    localStorage.setItem("ws.symbol", "LMNO");
    const symbols = () => [...app().querySelectorAll('[aria-label^="Buy "]')].map((b) => b.getAttribute("aria-label")!.slice(4).split(":")[0]);
    await goTo("/");
    expect(symbols()).toEqual(["LMNO"]);
    await goTo("/ideas");
    button("Open chart").click();
    await settle();
    expect(app().className).toBe("ws-app has-rail");
    expect(symbols()).toEqual(["ABCD"]);
    expect(localStorage.getItem("ws.symbol")).toBe("ABCD");
    expect(location.pathname).toBe("/");
    expect(new URLSearchParams(location.search).get("symbol")).toBe("ABCD");
    // Kept as the Desk's own: opened again from another page, it is still that one.
    await goTo("/market");
    await goTo("/");
    expect(symbols()).toEqual(["ABCD"]);
  });

  /** The strip's own rules in a narrow window, as written, the last one that says a thing about an element. */
  const narrow = async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const rules = [...css.matchAll(/@media \(max-width: 760px\) \{((?:[^{}]*\{[^{}]*\})*)\s*\}/g)].flatMap((b) => [...b[1].matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => ({ on: m[1].trim(), says: m[2] }))).filter((r) => r.on.startsWith("nav.fkeys"));
    return { rules, of: (el: Element, what: string) => rules.filter((r) => el.matches(r.on)).map((r) => new RegExp(`(?:^|[\\s;])${what}: ([^;]+);`).exec(r.says)?.[1]).filter(Boolean).at(-1) };
  };

  it("with the tape showing, what could not be done takes the tape's room in a narrow window", async () => {
    match = ["max-width: 760px"];
    await goTo("/market");
    expect([...strip().children].map((e) => e.className.split(" ")[0])).toEqual(["wtape", "spacer", "bad"]);
    expect(app().querySelector("header.top .top-more .tone-picker + .hk-btn + .log-out")).not.toBeNull();
    const { of } = await narrow();
    const line = strip().querySelector<HTMLElement>(':scope > [role="alert"]')!;
    const tape = strip().querySelector<HTMLElement>(":scope > .wtape")!;
    const was = tape.hidden;
    tape.hidden = false;
    expect(of(tape, "display")).toBeUndefined();
    line.hidden = false;
    // As wide as the tape was, its words scrolled inside it.
    expect([of(line, "min-width"), of(line, "overflow-x")]).toEqual(["0", "auto"]);
    expect(of(tape, "display")).toBe("none");
    line.hidden = true;
    expect(of(tape, "display")).toBeUndefined();
    tape.hidden = was;
  });

  it("Log out that did not reach the program says so at the foot and stays", async () => {
    await goTo("/market");
    const page = app().querySelector("#page");
    const said: string[] = [];
    const own = new Owner({ alive: () => true, lost: (w) => void said.push(w) });
    own.keep({ gen: own.now, api: "/api/webull/live", broker: "webull", live: true, account: "WL", where: "WL", who: "Tile 1", body: {}, ref: "W1", words: "BUY 1 ABCD", until: Date.now() + 60_000 });
    up = false;
    button("Log out").click();
    // What was previewed ends while the session still stands, and its form says so.
    expect(said).toEqual([SIGNED_OUT_WORDS]);
    expect(calls.filter((c) => c.startsWith("POST"))).toEqual(["POST /api/webull/live/end", "POST /api/logout"]);
    button("Log out").click();
    await settle();
    expect(calls.filter((c) => c === "POST /api/logout")).toHaveLength(1);
    expect(app().querySelector("#page")).toBe(page);
    expect(strip().textContent).toContain("Not logged out: the program did not answer. You are still signed in.");
    expect(own.why()).toBeNull();
    void own.kill();
    up = true;
    await goTo("/market");
    expect(strip().textContent).not.toContain("Not logged out");
  });

  it("a failed look at the session has a Try again button here too", async () => {
    up = false;
    window.dispatchEvent(new Event("station:logged-out"));
    await settle();
    expect(app().textContent).toContain("The program did not answer.");
    up = true;
    button("Try again").click();
    await settle();
    expect(app().className).toBe("has-rail");
  });

  it("sign-in and first-run boxes are 16 px or more on a touch screen, and no other box is", async () => {
    signedIn = false;
    window.dispatchEvent(new Event("station:logged-out"));
    await settle();
    expect(app().querySelectorAll("form.signin input")).toHaveLength(2);
    const { firstRun } = await import("../src/pages/setup");
    const root = document.createElement("div");
    firstRun(root, { may_send_secrets: true }, () => {});
    expect(root.querySelectorAll('form.signin input[type="password"]')).toHaveLength(2);
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8");
    expect(css).toMatch(/@media \(pointer: coarse\) \{ form\.signin input \{ font-size: max\(16px, 1em\); \} \}/);
    // Every finger-high button asks for a finger, so a narrow window with a mouse keeps its own.
    for (const m of css.matchAll(/min-height: 4[04]px/g)) expect(css.slice(css.lastIndexOf("@media", m.index), m.index).split("{")[0]).toContain("pointer: coarse");
  });
});
