import { expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./chartlibstub")).chartLib);

import { setBusFactory } from "../src/windows";

const settle = async () => {
  for (let i = 0; i < 12; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 40));
};

it("the desk: Trade stays in this window without a rail, its pages open from the JZ mark, and the others have quiet heads", async () => {
  const subs = new Map<string, Set<(m: any) => void>>();
  const posted: { name: string; m: any }[] = [];
  // Find answers from the moment it is open.
  let findOpen = false;
  setBusFactory((name) => ({
    post: (m) => {
      posted.push({ name, m });
      if (name === "jz.desk" && (m as any).ask && findOpen) queueMicrotask(() => hear("jz.desk", { part: "find" }));
    },
    on: (fn) => {
      if (!subs.has(name)) subs.set(name, new Set());
      subs.get(name)!.add(fn);
      return () => subs.get(name)!.delete(fn);
    },
  }));
  const hear = (name: string, m: object): void => [...(subs.get(name) ?? [])].forEach((f) => f({ from: "f", ...m }));
  vi.stubGlobal("fetch", async (path: string) => {
    const ok = (b: unknown) => new Response(JSON.stringify(b), { status: 200 });
    if (path === "/api/session") return ok({ logged_in: true, mode: "paper" });
    if (path === "/api/live") return ok({ modes: { me: { mode: "live" } }, holds_login: false });
    return new Response(JSON.stringify({ error: "no such endpoint" }), { status: 404 });
  });
  const open = vi.spyOn(window, "open").mockImplementation(() => ({ focus() {}, close() {}, closed: false, location: { href: "x" } }) as any);
  document.body.innerHTML = '<div id="app"></div><div id="src" role="status" hidden></div>';
  history.replaceState(null, "", "/ticket?symbol=QMVR");
  localStorage.setItem("ws.symbol", "QMVR");
  await import("../src/main");
  await settle();
  const app = document.getElementById("app")!;
  const visit = async (url: string) => {
    history.replaceState(null, "", url);
    window.dispatchEvent(new PopStateEvent("popstate"));
    await settle();
  };
  const menu = () => [...app.querySelectorAll<HTMLButtonElement>(".win-list button:not([hidden])")];
  const line = (words: string) => menu().find((b) => b.textContent === words)!;

  // From any page: this window becomes Trade, on the desk's link.
  app.querySelector<HTMLButtonElement>(".win-btn")!.click();
  expect(menu().slice(0, 2).map((b) => b.textContent)).toEqual(["Open the desk", "New chart window"]);
  line("Open the desk").click();
  await settle();
  expect(open.mock.calls.map((c) => c[0])).toEqual(["/w/find?link=1&symbol=QMVR", "/?layout=READ&w=1&link=1&symbol=QMVR", "/w/money?link=1&symbol=QMVR"]);
  expect(location.pathname).toBe("/");
  expect(new URLSearchParams(location.search).get("link")).toBe("1");
  expect(new URLSearchParams(location.search).get("symbol")).toBe("QMVR");

  // The rail goes while one of them is open; the mark opens it over the page, Esc and a press elsewhere close it.
  expect(app.classList.contains("desk-open")).toBe(false);
  findOpen = true;
  hear("jz.desk", { part: "find" });
  expect(app.classList.contains("desk-open")).toBe(true);
  // Only with Money open does the order column leave the day's result to it.
  expect(app.classList.contains("desk-money")).toBe(false);
  hear("jz.desk", { part: "money" });
  expect(app.classList.contains("desk-money")).toBe(true);
  hear("jz.desk", { part: "find" });
  expect(app.classList.contains("desk-money")).toBe(false);
  const mark = app.querySelector<HTMLButtonElement>(".top .jz-mark")!;
  mark.click();
  expect(app.classList.contains("rail-out")).toBe(true);
  expect(app.querySelector("nav.rail")!.contains(document.activeElement)).toBe(true);
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  expect(app.classList.contains("rail-out")).toBe(false);
  expect(document.activeElement).toBe(mark);
  mark.click();
  app.querySelector<HTMLElement>("main")!.click();
  expect(mark.getAttribute("aria-expanded")).toBe("false");

  // Pressed again here, nothing typed in Trade is lost: the page is not drawn anew.
  const page = app.querySelector("#page");
  app.querySelector<HTMLButtonElement>(".win-btn")!.click();
  line("Open the desk").click();
  await settle();
  expect(app.querySelector("#page")).toBe(page);

  // Another page of the Trade window keeps the mark; back at Trade the link stands again.
  await visit("/accounts");
  expect(app.classList.contains("desk-open")).toBe(true);
  await visit("/");
  expect(new URLSearchParams(location.search).get("link")).toBe("1");
  app.querySelector<HTMLButtonElement>(".win-btn")!.click();
  expect(menu()[1].textContent).toBe("Close the desk");

  // The heads of the others.
  const head = () => app.querySelector<HTMLElement>(".win-top")!;
  for (const [url, name] of [["/w/find?link=1&symbol=QMVR", "Find"], ["/w/money?link=1&symbol=QMVR", "Money"]]) {
    await visit(url);
    expect(head().querySelector(".win-name")?.textContent).toBe(name);
    expect(document.title).toBe(`${name} · JZ Terminal`);
    expect(app.querySelector(`main .${name.toLowerCase()}-page`)).not.toBeNull();
    expect(head().querySelector(".win-about")?.textContent).toBe("");
    expect(head().querySelector(".win-link")?.childElementCount).toBe(0);
    expect(head().querySelector(".notices-btn")).not.toBeNull();
    expect(head().querySelector(".live-badge")).toBeNull();
    expect(app.querySelector("nav.rail, .news-ticker, .money-slot > *")).toBeNull();
    expect([...head().querySelectorAll(".fold button")].map((b) => b.textContent)).toContain("Close the desk");
  }

  // Read starts with the symbol the others show now, and its head follows a pick.
  hear("jz.link", { link: "1", symbol: "ZLTX" });
  localStorage.setItem("jz.link.last.v1", JSON.stringify({ "1": "ZLTX" }));
  await visit("/?layout=READ&w=1&link=1&symbol=QMVR");
  expect(head().querySelector(".win-name")?.textContent).toBe("Read");
  expect(head().querySelector(".win-about")?.textContent).toBe("ZLTX");
  expect(head().querySelector(".win-link .link-dot")?.textContent).toBe("LINK 1");
  hear("jz.link", { link: "1", symbol: "HPRQ" });
  expect(head().querySelector(".win-about")?.textContent).toBe("HPRQ");
  expect(document.title).toBe("HPRQ · Read · JZ Terminal");
  setBusFactory(null);
  document.body.innerHTML = "";
}, 20_000);
