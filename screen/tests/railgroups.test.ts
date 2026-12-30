import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { ADDON_PAGES, FKEYS, GROUPS, PAGES, PAGES_CHANGED, SCANNER_KEY, groupOf, keyFor, listAddon, oldBotsPath, oldFeedPath, pageFor } from "../src/nav";
import { pageRail, pageTabs, rememberPage } from "../src/rail";
import { parseCommand } from "../src/command";
import { daytradeSwitch } from "../src/daytrade/switch";

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};
const names = (el: Element) => [...el.querySelectorAll("a")].map((a) => a.textContent);
const hrefs = (el: Element) => [...el.querySelectorAll("a")].map((a) => a.getAttribute("href"));
const lit = (el: Element) => [...el.querySelectorAll("[aria-current]")].map((a) => a.textContent);
const icon = (rail: Element, name: string) => [...rail.querySelectorAll("a")].find((a) => a.textContent === name)!;
const SEVEN = ["Trade", "Scan", "Accounts", "AskJ", "Kalshi", "Review", "Settings"];
/** While the Day trade page is on. */
const EIGHT = ["Trade", "Day trade", ...SEVEN.slice(1)];
const HIDDEN = ["/strategies", "/fills"];

beforeEach(() => localStorage.clear());
afterEach(() => {
  listAddon("/daytrade", false);
  listAddon("/holdings", false);
  for (const p of PAGES) delete p.real;
  vi.restoreAllMocks();
});

describe("the groups", () => {
  it("hold every page exactly once, and only pages that exist", () => {
    const all = [...PAGES, ...ADDON_PAGES].map((p) => p.path).sort();
    expect(GROUPS.flatMap((g) => g.pages).sort()).toEqual(all);
  });

  it("the rail is seven icons, Day trade after Trade while it is on, the group of the open page lit", () => {
    for (const p of PAGES.filter((x) => !HIDDEN.includes(x.path))) {
      rememberPage(p.path);
      const rail = pageRail(p.path);
      expect(names(rail)).toEqual(SEVEN);
      expect(lit(rail)).toEqual([groupOf(p.path)!.name]);
    }
    const icons = [...pageRail("/strategies").querySelectorAll("svg path")].map((x) => x.getAttribute("d"));
    expect(icons.every(Boolean)).toBe(true);
    expect(new Set(icons).size).toBe(8);
    listAddon("/daytrade", true);
    expect(names(pageRail("/"))).toEqual(EIGHT);
    expect(lit(pageRail("/daytrade"))).toEqual(["Day trade"]);
  });

  it("the tabs show the group's pages in order, the open one lit, each with its F-key; none on the main screen", () => {
    expect(pageTabs("/").hidden).toBe(true);
    expect(names(pageTabs("/"))).toEqual([]);
    const row = pageTabs("/market");
    expect(row.hidden).toBe(false);
    expect(names(row)).toEqual(["Trade", "Ticket", "Options", "Market"]);
    expect(lit(row)).toEqual(["Market"]);
    expect(names(pageTabs("/ideas"))).toEqual(["Scanner", "Watches", "Ideas"]);
    expect(names(pageTabs("/accounts"))).toEqual(["Accounts", "Books"]);
    expect(names(pageTabs("/news"))).toEqual(["AskJ", "In play", "Bots", "News"]);
    expect(names(pageTabs("/bots"))).toEqual(["AskJ", "In play", "Bots", "News"]);
    expect(names(pageTabs("/logs"))).toEqual(["Replay", "Research", "Logs"]);
    expect(names(pageTabs("/limits"))).toEqual(["Setup", "Limits"]);
    for (const p of PAGES)
      for (const a of pageTabs(p.path).querySelectorAll("a")) {
        expect(a.dataset.nav).toBe("1");
        expect(a.getAttribute("aria-keyshortcuts")).toBe(keyFor(a.pathname));
      }
  });

  it("no row for a group with one listed page", () => {
    expect(pageTabs("/kalshi").hidden).toBe(true);
    expect(names(pageTabs("/kalshi"))).toEqual([]);
  });

  it("Day trade and Holdings are there only while listed; open but not listed, their icon stays lit", () => {
    expect(names(pageRail("/"))).not.toContain("Day trade");
    expect(lit(pageRail("/daytrade"))).toEqual(["Day trade"]);
    expect(lit(pageRail("/holdings"))).toEqual(["Accounts"]);
    listAddon("/daytrade", true);
    listAddon("/holdings", true);
    expect(pageTabs("/daytrade").hidden).toBe(true);
    expect(names(pageTabs("/accounts"))).toEqual(["Accounts", "Holdings", "Books"]);
  });

  it("Books is a tab of Accounts, with no Bots icon", () => {
    rememberPage("/books");
    const rail = pageRail("/books");
    expect(names(rail)).toEqual(SEVEN);
    expect(lit(rail)).toEqual(["Accounts"]);
    expect(icon(rail, "Accounts").getAttribute("href")).toBe("/books");
    expect(lit(pageTabs("/books"))).toEqual(["Books"]);
    expect(parseCommand("books")).toEqual({ kind: "page", path: "/books" });
    PAGES.find((p) => p.path === "/books")!.real = true;
    expect(icon(pageRail("/"), "Accounts").classList.contains("real")).toBe(true);
    expect(names(pageRail("/"))).toEqual(SEVEN);
  });

  it("listing a page tells the screen once, and only on a change", () => {
    const heard = vi.fn();
    window.addEventListener(PAGES_CHANGED, heard);
    listAddon("/daytrade", false);
    expect(heard).toHaveBeenCalledTimes(0);
    listAddon("/daytrade", true);
    listAddon("/daytrade", true);
    expect(heard).toHaveBeenCalledTimes(1);
    listAddon("/daytrade", false);
    expect(heard).toHaveBeenCalledTimes(2);
    window.removeEventListener(PAGES_CHANGED, heard);
  });
});

describe("the page an icon opens", () => {
  it("is the first until one was used, then the one last used; Trade is always the main screen", () => {
    expect(hrefs(pageRail("/kalshi"))).toEqual(["/", "/scanner", "/accounts", "/askj", "/kalshi", "/replay", "/setup"]);
    rememberPage("/market");
    rememberPage("/logs");
    const rail = pageRail("/kalshi");
    expect(hrefs(rail)).toEqual(["/", "/scanner", "/accounts", "/askj", "/kalshi", "/logs", "/setup"]);
    expect(icon(rail, "Review").getAttribute("aria-keyshortcuts")).toBe("F6");
    expect(icon(rail, "Review").title).toBe("Review: Logs (F6)");
    expect(icon(rail, "Trade").getAttribute("aria-keyshortcuts")).toBe("F1");
  });

  it("falls back to the first when the kept page is off, unknown, of another group or unreadable", () => {
    rememberPage("/holdings");
    expect(icon(pageRail("/kalshi"), "Accounts").getAttribute("href")).toBe("/accounts");
    listAddon("/holdings", true);
    expect(icon(pageRail("/kalshi"), "Accounts").getAttribute("href")).toBe("/holdings");
    for (const bad of ["", "/nowhere", "/logs", "https://example.com/", "{"]) {
      localStorage.setItem("rail.last.accounts", bad);
      expect(icon(pageRail("/kalshi"), "Accounts").getAttribute("href")).toBe("/accounts");
    }
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    expect(() => rememberPage("/books")).not.toThrow();
    expect(icon(pageRail("/kalshi"), "Accounts").getAttribute("href")).toBe("/accounts");
  });
});

describe("the pages off the rail", () => {
  it("stay in PAGES, on their address, F-key and command, with a Strategies icon and row while one is open", () => {
    expect(names(pageRail("/"))).toEqual(SEVEN);
    for (const path of HIDDEN) {
      expect(pageFor(path).path).toBe(path);
      expect(PAGES.map((p) => p.path)).toContain(path);
      rememberPage(path);
      const rail = pageRail(path);
      expect(names(rail)).toEqual([...SEVEN, "Strategies"]);
      expect(lit(rail)).toEqual(["Strategies"]);
      expect(names(pageTabs(path))).toEqual(["Strategies", "Missed fill"]);
      expect(lit(pageTabs(path))).toEqual([pageFor(path).name]);
    }
    expect(FKEYS.find((f) => f.key === "F4")?.path).toBe("/strategies");
    expect(parseCommand("strategies")).toEqual({ kind: "page", path: "/strategies" });
    expect(parseCommand("missed fill")).toEqual({ kind: "page", path: "/fills" });
    expect(parseCommand("bots")).toEqual({ kind: "page", path: "/bots" });
  });

  it("the first bots' address opens Bots, in its own window if it was one, and a page kept from then is not opened", () => {
    expect(oldBotsPath("/oldbots", "")).toBe("/bots");
    expect(oldBotsPath("/oldbots", "?layout=BOTS&symbol=QMVR")).toBe("/bots");
    expect(oldBotsPath("/oldbots", "?w=1&link=2")).toBe("/bots?w=1");
    for (const search of ["", "?id=7", "?w=1", "?layout=BOTS"]) expect(oldBotsPath("/bots", search), search).toBeNull();
    expect(oldBotsPath("/", "?layout=BOTS")).toBeNull();
    localStorage.setItem("rail.last.bots", "/oldbots");
    PAGES.find((p) => p.path === "/strategies")!.real = true;
    expect(icon(pageRail("/"), "Strategies").getAttribute("href")).toBe("/strategies");
  });

  it("an old address of AskJ Studio's live feed opens In play, and so does that tab left open, once", () => {
    for (const path of ["/askj", "/phone/askj"]) {
      expect(oldFeedPath(path, "?tab=feed")).toBe("/inplay");
      expect(oldFeedPath(path, "?tab=feed&symbol=QMVR")).toBe("/inplay?symbol=QMVR");
      expect(oldFeedPath(path, "")).toBeNull();
      expect(oldFeedPath(path, "?tab=lab")).toBeNull();
    }
    localStorage.setItem("askj.studio.tab", "feed");
    expect(oldFeedPath("/news", "")).toBeNull();
    expect(oldFeedPath("/askj", "?tab=lab")).toBeNull();
    localStorage.setItem("askj.studio.tab", "feed");
    expect(oldFeedPath("/askj", "")).toBe("/inplay");
    expect(oldFeedPath("/askj", "")).toBeNull();
    localStorage.setItem("askj.studio.tab", "lab");
    expect(oldFeedPath("/askj", "")).toBeNull();
    expect(localStorage.getItem("askj.studio.tab")).toBe("lab");
  });

  it("the F-keys are as they were", () => {
    expect([...FKEYS, SCANNER_KEY].map((f) => `${f.key} ${f.path}`)).toEqual([
      "F1 /", "F2 /market", "F3 /ticket", "F4 /strategies", "F5 /limits", "F6 /logs", "F7 /news", "F8 /watches", "F9 /research", "F10 /scanner",
    ]);
  });
});

describe("a page in real money", () => {
  const red = (el: Element) => [...el.querySelectorAll("a.real")].map((a) => a.textContent);

  it("is red on its tab and turns its group's icon red from every page", () => {
    expect(red(pageRail("/"))).toEqual([]);
    PAGES.find((p) => p.path === "/ticket")!.real = true;
    expect(red(pageRail("/"))).toEqual(["Trade"]);
    expect(red(pageRail("/kalshi"))).toEqual(["Trade"]);
    expect(red(pageTabs("/market"))).toEqual(["Ticket"]);
    expect(red(pageTabs("/ideas"))).toEqual([]);
  });

  it("brings the Strategies icon on in red when it is one of the pages off the rail", () => {
    PAGES.find((p) => p.path === "/strategies")!.real = true;
    const rail = pageRail("/");
    expect(names(rail)).toEqual([...SEVEN, "Strategies"]);
    expect(red(rail)).toEqual(["Strategies"]);
    expect(lit(rail)).toEqual(["Trade"]);
  });

  it("stays red over amber: its styles come after the lit and hover ones", async () => {
    const { readFileSync } = await import(/* @vite-ignore */ "node:" + "fs");
    const css = readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8") as string;
    for (const a of ["rail-a", "page-tab"]) {
      const real = css.indexOf(`a.${a}.real { color: var(--red); }`);
      for (const state of [":hover", "[aria-current"]) {
        expect(css.indexOf(`.${a}${state}`)).toBeGreaterThan(0);
        expect(real).toBeGreaterThan(css.indexOf(`.${a}${state}`));
      }
    }
    expect(css).toContain(".page-tabs[hidden] { display: none; }");
  });
});

describe("the running screen", () => {
  it("draws rail and row, follows the Day trade switch without redrawing the page, and gives a window neither", async () => {
    let on = false;
    vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
      const answer = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
      if (path === "/api/session") return answer({ logged_in: true, mode: "paper" });
      if (path === "/api/setup/daytrade") {
        if (init.method === "POST") on = JSON.parse(String(init.body)).on;
        return answer({ on, src: "made-up" });
      }
      if (path === "/api/daytrade" && on) return answer({ on: true });
      return answer({ error: "no such endpoint" }, 404);
    });
    document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
    localStorage.setItem("rail.more", "1");
    history.replaceState(null, "", "/kalshi");
    await import("../src/main");
    await settle();
    const app = document.getElementById("app")!;
    const rail = () => app.querySelector("nav.rail")!;
    const row = () => app.querySelector<HTMLElement>("nav.page-tabs")!;
    const press = (key: string) => document.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));

    expect(names(rail())).toEqual(SEVEN);
    expect(lit(rail())).toEqual(["Kalshi"]);
    expect(row().hidden).toBe(true);
    expect(rail().textContent).not.toContain("More");

    press("F2");
    await settle();
    expect(location.pathname).toBe("/market");
    expect(names(row())).toEqual(["Trade", "Ticket", "Options", "Market"]);
    expect(row().closest("header.top")).not.toBeNull();
    const foot = () => [...rail().querySelectorAll(".rail-foot .rail-a")].map((e) => e.textContent);
    expect(foot()).toEqual(["Record", "Level 2", "List", "News", "Windows"]);
    const more = app.querySelector("header.top .top-more")!;
    for (const sel of [".hk-btn", ".tone-picker", ".log-out", ".money-slot", ".conn", 'a[href="/daytrade"]']) expect(!!more.querySelector(sel), sel).toBe(!sel.includes("daytrade"));

    const page = app.querySelector("#page");
    const box = daytradeSwitch();
    document.body.append(box);
    await settle();
    box.querySelector<HTMLButtonElement>("button.onoff")!.click();
    await settle();
    expect(names(rail())).toEqual(EIGHT);
    expect(more.querySelector('a[href="/daytrade"]')).not.toBeNull();
    expect(foot()).toEqual(["Record", "Level 2", "List", "News", "Windows"]);
    expect(app.querySelector("#page")).toBe(page);
    expect(app.querySelectorAll("nav.rail, nav.page-tabs")).toHaveLength(2);

    icon(rail(), "Day trade").click();
    await settle();
    expect(location.pathname).toBe("/daytrade");
    expect(lit(rail())).toEqual(["Day trade"]);
    press("F6");
    await settle();
    expect(lit(rail())).toEqual(["Review"]);
    icon(rail(), "Day trade").click();
    await settle();
    expect(location.pathname).toBe("/daytrade");

    on = false;
    press("F4");
    await settle();
    expect(location.pathname).toBe("/strategies");
    expect(lit(rail())).toEqual(["Strategies"]);
    expect(names(row())).toEqual(["Strategies", "Missed fill"]);
    expect(names(rail())).not.toContain("Day trade");

    const visit = async (url: string) => {
      history.replaceState(null, "", url);
      window.dispatchEvent(new PopStateEvent("popstate"));
      await settle();
    };
    await visit("/daytrade");
    expect(row().hidden).toBe(true);
    expect(lit(rail())).toEqual(["Day trade"]);

    await visit("/oldbots?layout=BOTS&symbol=QMVR");
    expect(location.pathname + location.search).toBe("/bots");
    await visit("/bots");
    expect(location.pathname).toBe("/bots");
    expect(names(row())).toEqual(["AskJ", "In play", "Bots", "News"]);
    expect(app.querySelector("main#page.pg")).not.toBeNull();

    await visit("/nowhere");
    expect(lit(rail())).toEqual(["Trade"]);
    expect(row().hidden).toBe(true);

    localStorage.setItem("rail.last.review", "/logs");
    for (const url of ["/research?w=1", "/w/news"]) {
      await visit(url);
      expect(app.querySelector("nav.rail")).toBeNull();
      expect(app.querySelector("nav.page-tabs")).toBeNull();
      listAddon("/holdings", !url.includes("/w/"));
      expect(app.querySelector("nav.rail, nav.page-tabs")).toBeNull();
    }
    expect(localStorage.getItem("rail.last.review")).toBe("/logs");
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
  }, 20_000);
});
