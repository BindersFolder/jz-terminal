import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { Side } from "../src/daytrade/tile";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);
vi.mock("../src/phone/welcome", () => ({ welcome: () => {} }));
vi.mock("../src/phone/scan", () => ({ scanView: () => () => {} }));
vi.mock("../src/phone/trade", () => ({ pickSymbol: () => {}, tradeView: (_: HTMLElement, __: unknown, ___?: Side) => () => {} }));

import { LEAVE, Owner, orderNotice, orderNotices } from "../src/orderreq";
import { setBusFactory } from "../src/windows";

const posted: any[] = [];
setBusFactory(() => ({ post: (m) => void posted.push(m), on: () => () => {} }));

const NO_ANSWER = "The program did not answer. Is the trading service running?";
let up = true;
let signedIn = true;
let build = "aaaa";
let hidden = false;
const calls: string[] = [];
const loads: string[] = [];

const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0));
};
const app = () => document.getElementById("app")!;
const text = () => app().textContent ?? "";
const button = (words: string, within: ParentNode = app()) => [...within.querySelectorAll("button")].find((b) => b.textContent!.trim().startsWith(words)) as HTMLButtonElement;
const bar = () => app().querySelector<HTMLElement>(".ph-bar");
const barSays = () => (bar() && !bar()!.hidden ? bar()!.querySelector("span")!.textContent : "");
const asks = (what: string) => calls.filter((c) => c === what).length;
async function see(on: boolean) {
  hidden = !on;
  document.dispatchEvent(new Event("visibilitychange"));
  await settle();
}
async function goTo(path: string) {
  history.pushState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await settle();
}

beforeAll(async () => {
  sessionStorage.clear();
  localStorage.clear();
  document.head.innerHTML = '<meta name="station-build" content="aaaa" />';
  document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
  Object.defineProperty(document, "hidden", { configurable: true, get: () => hidden });
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
  const real = window.location;
  vi.stubGlobal(
    "location",
    new Proxy({} as any, {
      get: (_, k) => (k === "assign" ? (u: string) => void loads.push(u) : k === "reload" ? () => void loads.push("reload") : (real as any)[k]),
    }),
  );
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    calls.push(`${init.method ?? "GET"} ${path}`);
    if (!up) throw new TypeError("Load failed");
    const ok = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
    if (path === "/phone") return new Response(`<!doctype html><html><head>\n    <meta name="station-build" content="${build}" /></head><body></body></html>`, { status: 200 });
    if (path === "/api/session") return ok(signedIn ? { logged_in: true, mode: "paper" } : { logged_in: false, may_send_secrets: true });
    if (path === "/api/logout") {
      signedIn = false;
      return ok({ ok: true });
    }
    return ok({ error: "no such endpoint" }, 404);
  });
  up = false;
  history.replaceState(null, "", "/phone/more");
  await import("../src/main");
  await settle();
});
afterAll(() => {
  delete (document as any).hidden;
  vi.unstubAllGlobals();
});
beforeEach(() => {
  calls.length = loads.length = posted.length = 0;
});

describe("opening the phone app", () => {
  it("a first read that fails says so, with a button that looks again", async () => {
    expect(text()).toContain(NO_ANSWER);
    button("Try again").click();
    await settle();
    expect(asks("GET /api/session")).toBe(1);
    expect(text()).toContain(NO_ANSWER);
    expect(button("Try again").disabled).toBe(false);
    up = true;
    button("Try again").click();
    await settle();
    expect(app().querySelector("h1")?.textContent).toBe("More");
    expect(location.pathname).toBe("/phone/more");
  });

  it.each([
    ["the connection comes back", () => void window.dispatchEvent(new Event("online"))],
    ["the phone is unlocked", () => void document.dispatchEvent(new Event("visibilitychange"))],
  ])("looks again by itself when %s, and not while out of sight", async (_, act) => {
    up = false;
    window.dispatchEvent(new Event("station:logged-out"));
    await settle();
    expect(text()).toContain(NO_ANSWER);
    calls.length = 0;
    hidden = true;
    act();
    await settle();
    expect(calls).toEqual([]);
    hidden = false;
    up = true;
    act();
    await settle();
    expect(app().querySelector("h1")?.textContent).toBe("More");
  });

  it("looks once more when the read that was out as the phone slept fails", async () => {
    let fail: () => void = () => {};
    const was = globalThis.fetch;
    let first = true;
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) => {
      if (path !== "/api/session" || !first) return was(path, init);
      first = false;
      return new Promise((_, no) => (fail = () => no(new TypeError("Load failed"))));
    });
    window.dispatchEvent(new Event("station:logged-out"));
    await settle();
    await see(true);
    fail();
    await settle();
    expect(app().querySelector("h1")?.textContent).toBe("More");
    vi.stubGlobal("fetch", was);
  });
});

describe("logging out on the phone", () => {
  const tapOut = async () => {
    button("Log out").click();
    button("Tap again").click();
    await settle();
  };

  it("that did not reach the program says so and stays signed in", async () => {
    up = false;
    const page = app().querySelector("#page");
    await tapOut();
    expect(asks("POST /api/logout")).toBe(1);
    expect(app().querySelector("#page")).toBe(page);
    expect(text()).toContain("Not logged out: the program did not answer. You are still signed in.");
    expect(text()).not.toContain(NO_ANSWER);
    expect(button("Log out").disabled).toBe(false);
    expect(posted).toEqual([]);
    // Signed in again for the order forms too, and the order notes come back.
    const own = new Owner({ alive: () => true });
    expect(own.why()).toBeNull();
    void own.kill();
    up = true;
  });

  it("is said over whatever page is open by then", async () => {
    up = false;
    button("Log out").click();
    button("Tap again").click();
    await goTo("/phone/scan");
    expect(barSays()).toContain("Not logged out");
    await goTo("/phone/more");
    expect(barSays()).toBe("");
    up = true;
  });

  it("that reached it shows the sign-in page, whose boxes Safari does not zoom into", async () => {
    await tapOut();
    expect(app().querySelector('form.signin input[type="password"]')).not.toBeNull();
    expect(posted.map((p) => p.kind)).toEqual(["out"]);
    signedIn = true;
    await see(true);
    expect(app().querySelector("h1")?.textContent).toBe("More");
  });
});

describe("a new version of the program", () => {
  it("is said in a small bar when the app comes back into view, and nothing reloads by itself", async () => {
    await goTo("/phone");
    await see(true);
    expect(barSays()).toBe("");
    build = "bbbb";
    await see(false);
    expect(barSays()).toBe("");
    const order = [...app().children].filter((e) => e !== bar());
    await see(true);
    expect(barSays()).toBe("JZ Terminal was updated");
    // Nothing on the page gave way for it.
    expect([...app().children].filter((e) => e !== bar())).toEqual(order);
    expect(bar()!.closest("main")).toBeNull();
    expect(loads).toEqual([]);
  });

  it("stays from tab to tab until Reload or ×, and is not said again for the same version", async () => {
    await goTo("/phone/scan");
    expect(barSays()).toBe("JZ Terminal was updated");
    (bar()!.querySelector('[aria-label="Close"]') as HTMLButtonElement).click();
    expect(barSays()).toBe("");
    await see(true);
    await goTo("/phone/more");
    expect(barSays()).toBe("");
    build = "cccc";
    await see(true);
    expect(barSays()).toBe("JZ Terminal was updated");
    button("Reload", bar()!).click();
    await settle();
    expect(loads).toEqual(["reload"]);
  });

  it("is asked for again at the next tab or once online when the program did not answer on the way back", async () => {
    await goTo("/phone/more");
    build = "dddd";
    up = false;
    await see(true);
    up = true;
    calls.length = 0;
    window.dispatchEvent(new Event("online"));
    await settle();
    expect(barSays()).toBe("JZ Terminal was updated");
    build = "aaaa";
    await see(true);
    expect(barSays()).toBe("");
    calls.length = 0;
    await goTo("/phone/scan");
    expect(asks("GET /phone")).toBe(0);
    await goTo("/phone/more");
  });
});

describe("Reload under More", () => {
  it("loads the page again, but not into the browser's own error page", async () => {
    up = false;
    button("Reload").click();
    await settle();
    expect(loads).toEqual([]);
    expect(text()).toContain("Not loaded: the program did not answer.");
    up = true;
    button("Reload").click();
    await settle();
    expect(loads).toEqual(["reload"]);
    expect(app().querySelector('main [role="alert"]')?.textContent ?? "").toBe("");
  });

  it.each([
    ["went to another page", () => void goTo("/phone/scan")],
    ["pressed something else on the page", () => document.getElementById("page")!.querySelector("h1")!.dispatchEvent(new MouseEvent("click", { bubbles: true }))],
  ])("does not load under a finger that %s while the program was asked", async (_, act) => {
    await goTo("/phone/more");
    const was = globalThis.fetch;
    let answer: () => void = () => {};
    vi.stubGlobal("fetch", (path: string, init?: RequestInit) =>
      path === "/api/session" ? new Promise((yes) => (answer = () => yes(new Response(JSON.stringify({ logged_in: true }), { status: 200 })))) : was(path, init),
    );
    let ended = 0;
    button("Reload").click();
    expect(button("Reload").disabled).toBe(true);
    act();
    await settle();
    const end = () => ended++;
    window.addEventListener(LEAVE, end);
    answer();
    await settle();
    window.removeEventListener(LEAVE, end);
    vi.stubGlobal("fetch", was);
    expect(loads).toEqual([]);
    expect(ended).toBe(0);
    expect(text()).toContain("Not loaded: you had gone on with something else.");
    expect(sessionStorage.getItem("phone.say")).toBeNull();
    await goTo("/phone/more");
  });

  it("waits for an option order confirmed from its row, and for a note hidden in Stream-Safe", async () => {
    await goTo("/phone/more");
    const box = document.createElement("div");
    box.className = "hand-confirm";
    box.innerHTML = '<button class="go" disabled>Confirm</button>';
    document.getElementById("page")!.append(box);
    button("Reload").click();
    await settle();
    expect(text()).toContain("Not loaded: an order is on its way.");
    box.remove();
    const row = orderNotice("Tile 1", document.createElement("p"));
    window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: true }));
    button("Reload").click();
    await settle();
    expect(text()).toContain("Not loaded: an order note is hidden in Stream-Safe mode.");
    expect(loads).toEqual([]);
    window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: false }));
    row.querySelector("button")!.click();
  });

  it("waits for the order notes, which a load would lose", async () => {
    await goTo("/phone/more");
    const row = orderNotice("Tile 1", document.createElement("p"));
    button("Reload").click();
    await settle();
    expect(loads).toEqual([]);
    expect(text()).toContain("order notes");
    row.querySelector("button")!.click();
    expect(orderNotices()).toBeNull();
  });

  it("waits for an order on its way, said by its page or by its form as it goes", async () => {
    await goTo("/kalshi");
    build = "eeee";
    await see(true);
    expect(barSays()).toBe("JZ Terminal was updated");
    const page = document.getElementById("page")!;
    page.append(Object.assign(document.createElement("p"), { textContent: "Sending…" }));
    button("Reload", bar()!).click();
    await settle();
    expect(loads).toEqual([]);
    expect(barSays()).toContain("an order is on its way");

    (bar()!.querySelector('[aria-label="Close"]') as HTMLButtonElement).click();
    page.lastElementChild!.remove();
    let gone = 0;
    const leave = () => (gone++, void orderNotice("Tile 1 · BUY 5 ABCD:", document.createElement("p")));
    window.addEventListener(LEAVE, leave, { once: true });
    button("Reload", bar()!).click();
    await settle();
    expect(gone).toBe(1);
    expect(loads).toEqual([]);
    // Its form went: the page is drawn anew, and the answer comes to the notes.
    expect(document.getElementById("page")).not.toBe(page);
    expect(orderNotices()).not.toBeNull();
    expect(barSays()).toBe("Not loaded: an order is on its way, see its note. Other Previews are ended.");
    // The words have the whole line, and closing them brings Reload back.
    expect(button("Reload", bar()!)).toBeUndefined();
    (bar()!.querySelector('[aria-label="Close"]') as HTMLButtonElement).click();
    expect(button("Reload", bar()!)).toBeDefined();
    orderNotices()!.querySelector<HTMLButtonElement>(".order-notice button")!.click();
  });

  it("says that a Preview went with the page it was on", async () => {
    await goTo("/ticket");
    document.getElementById("page")!.append(Object.assign(document.createElement("button"), { textContent: "Send · paper" }));
    build = "ffff";
    await see(true);
    button("Reload", bar()!).click();
    await settle();
    expect(loads).toEqual(["reload"]);
    await goTo("/ticket");
    expect(barSays()).toBe("Loaded again. Any order previewed before is ended: preview again.");
    await goTo("/phone/more");
    expect(barSays()).not.toContain("previewed");
  });
});

describe("Full layout", () => {
  it("loads the page for real, so that the full layout does not run under the phone's rules", async () => {
    await goTo("/phone/more");
    const at = history.length;
    button("Full layout").click();
    await settle();
    expect(loads).toEqual(["/"]);
    expect(history.length).toBe(at);
    expect(sessionStorage.getItem("phone.mode")).toBeNull();
    expect(text()).not.toContain("Open /phone");
  });

  it("then Back to this page, kept by the browser, is the phone layout still", async () => {
    window.dispatchEvent(Object.assign(new Event("pageshow"), { persisted: true }));
    await settle();
    button("Options").click();
    await settle();
    expect(app().className).toBe("phone-app");
    expect(app().querySelector(".ph-back b")?.textContent).toBe("Options");
  });

  it("stays here, and says so, when the program does not answer", async () => {
    await goTo("/phone/more");
    up = false;
    button("Full layout").click();
    await settle();
    expect(loads).toEqual([]);
    expect(sessionStorage.getItem("phone.mode")).toBe("1");
    expect(text()).toContain("Not loaded: the program did not answer.");
    up = true;
  });
});

describe("a page of the full layout that opens the chart", () => {
  it("opens the Trade tab, not the desktop's Desk in the phone's frame", async () => {
    await goTo("/ideas");
    await goTo("/");
    expect(location.pathname).toBe("/phone");
    expect(app().querySelector(".ph-trade")).not.toBeNull();
    expect(app().querySelector(".ph-back")).toBeNull();
  });
});
