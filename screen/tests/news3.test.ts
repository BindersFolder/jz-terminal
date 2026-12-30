import { afterEach, describe, expect, it, vi } from "vitest";
import { headlineRow, moomooRow, newsView, readerBody } from "../src/news";
import { scoreboardPanel } from "../src/pages/setup";
import { notUsed, secCard, vendorCard } from "../src/pages/setupcards";

function answer(by: Record<string, unknown>) {
  const calls: { method: string; path: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init?.method ?? "GET", path, body: init?.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(by).find((k) => path.startsWith(k));
    const v = (key ? by[key] : { error: "no such endpoint" }) as { error?: string };
    return new Response(JSON.stringify(v), { status: v.error ? 404 : 200 });
  });
  return calls;
}
const settle = () => new Promise((r) => setTimeout(r, 0));

afterEach(() => vi.unstubAllGlobals());

describe("The reader: an SEC filing", () => {
  it("opens the filing's own page at sec.gov with one button, and reads nothing of it", () => {
    const out = readerBody(
      { id: 9, headline: "AAPL filed a Form 4 (insider trade)", source: "SEC", from: "The SEC's EDGAR filings (sec.gov), public", link: "https://www.sec.gov/Archives/edgar/data/320193/000032019326000119/0000320193-26-000119-index.htm", site: "sec.gov", reads: "link", link_words: "Open the filing at sec.gov" },
      () => {},
    );
    const root = document.createElement("div");
    root.append(...out);
    const a = root.querySelector("a.nout") as HTMLAnchorElement;
    expect(a.textContent).toBe("Open the filing at sec.gov");
    expect(a.target).toBe("_blank");
    expect(a.rel).toContain("noopener");
    expect(root.querySelector(".nstory")).toBeNull();
  });
});

describe("The reader: MarketNewsAPI's extras", () => {
  const meta = (more: object) => {
    const root = document.createElement("div");
    root.append(...readerBody({ id: 9, headline: "A deal", source: "ALPACA", from: "Alpaca", published_at: "2026-12-23T12:00:00Z", symbols: ["PLMF"], ...more }, () => {}));
    return root;
  };
  it("gives the publisher and the tone in the line under the headline, and one summary", () => {
    const root = meta({ publisher: "Palmfield Foods (Newsfile)", tone: { headline: 0.412, body: -0.2 }, summary: { text: "It was bought.", from: "written by MarketNewsAPI's AI" } });
    expect(root.querySelector(".nmeta")!.textContent).toContain(" · PLMF · Palmfield Foods (Newsfile) · Tone: headline +0.41, text −0.20");
    expect(root.querySelectorAll(".nsummary")).toHaveLength(1);
    expect(root.textContent).toContain("Summary: written by MarketNewsAPI's AI");
  });
  it("says only what there is", () => {
    expect(meta({ tone: { headline: null, body: -0.001 } }).querySelector(".nmeta")!.textContent).toMatch(/PLMF · Tone: text 0\.00$/);
    expect(meta({}).querySelector(".nmeta")!.textContent).toMatch(/PLMF$/);
  });
});

describe("News: the pages looked up at MarketNewsAPI", () => {
  const news = (archive: boolean) => ({ items: [], sources: [], my_symbols: [], archive });
  const article = (n: number) => ({ id: `art_${n}`, headline: `Story ${n}`, published_at: "2004-03-02T14:00:00Z", from: "Nasdaq", symbols: ["PLMF"], link: "https://www.nasdaq.com/a", site: "nasdaq.com", tone: { headline: 0.3, body: null }, summary: { text: "It is bought.", from: "written by MarketNewsAPI's AI" } });
  const shown = async (by: Record<string, unknown>) => {
    const calls = answer(by);
    const v = newsView();
    document.body.append(v.el);
    await v.refresh();
    const q = <T extends HTMLElement>(s: string) => v.el.querySelector(s) as T;
    return { calls, v, q, asked: () => calls.map((c) => c.path).filter((p) => /archive|trending|quotes/.test(p)) };
  };
  afterEach(() => document.body.replaceChildren());

  it("are not there while it is off, and ask nothing before a click", async () => {
    const off = await shown({ "/api/news": news(false) });
    expect(off.q("[data-page]")).toBeNull();
    const on = await shown({ "/api/news": news(true) });
    expect(on.q('[data-page="search"]').previousElementSibling!.textContent).toBe("TRENDING");
    on.q('[data-page="search"]').click();
    await settle();
    expect(on.asked()).toEqual([]);
  });

  it("shows the most written about with the app's own prices, and a click finds the articles", async () => {
    const { q, asked, v } = await shown({
      "/api/news/trending": { window: "24h", at: "2026-12-28T15:00:00Z", items: [{ symbol: "PLMF", articles: 1204 }, { symbol: "OAKR", articles: 1 }] },
      "/api/news/archive": { items: [article(1)], next: null },
      "/api/alpaca/quotes": { quotes: [{ symbol: "PLMF", last: 5.64, change_ratio: 0.124 }] },
      "/api/news": news(true),
    });
    q('[data-page="trending"]').click();
    await vi.waitFor(() => expect(q('li[data-symbol="PLMF"]').textContent).toContain("5.64+12.4%1,204"));
    expect(q('li[data-symbol="OAKR"]').textContent).toContain("OAKR—1");
    q<HTMLButtonElement>('li[data-symbol="PLMF"] button').click();
    await vi.waitFor(() => expect(q("[data-archive]")).not.toBeNull());
    expect(asked()).toEqual(["/api/news/trending?window=24h", "/api/alpaca/quotes?symbols=PLMF%2COAKR", expect.stringMatching(/^\/api\/news\/archive\?symbol=PLMF&from=\d{4}-\d\d-\d\d$/)]);
    v.setSymbol(null);
    expect(q("[data-archive]").closest<HTMLElement>(".nlookup")!.hidden).toBe(true);
  });

  it("searches what is typed, opens a story without asking again, and reads the next page", async () => {
    const { q, v, calls } = await shown({
      "/api/news/archive?words=%22rate+cut%22&tone=negative&cursor=c2": { items: [article(2)], next: null },
      "/api/news/archive": { items: [article(1)], next: "c2" },
      "/api/news": news(true),
    });
    q('[data-page="search"]').click();
    q<HTMLInputElement>(".nlook-words").value = '"rate cut"';
    q<HTMLSelectElement>('select[aria-label^="Tone"]').value = "negative";
    q<HTMLFormElement>("form").requestSubmit();
    await vi.waitFor(() => expect(q("[data-archive]")).not.toBeNull());
    q("[data-more]").click();
    await vi.waitFor(() => expect(v.el.querySelectorAll("[data-archive]")).toHaveLength(2));
    expect(q("[data-more]").hidden).toBe(true);
    const before = calls.length;
    q("[data-archive] .nopen").click();
    expect(q("[data-archive] .nmeta").textContent).toContain("Mar 2, 2004, 9:00 AM · Nasdaq · PLMF");
    expect(q(".nreader").textContent).toContain("Mar 2, 2004, 9:00 AM");
    expect(q(".nreader").textContent).toContain("It is bought.");
    expect(q(".nreader").textContent).toContain("Tone: headline +0.30");
    q("[data-back]").click();
    expect(q("[data-archive]").closest<HTMLElement>(".nlookup")!.hidden).toBe(false);
    expect(calls).toHaveLength(before);
  });

  it("says why nothing came", async () => {
    const { q, v } = await shown({ "/api/news/trending": { error: "MarketNewsAPI did not answer" }, "/api/news": news(true) });
    q('[data-page="trending"]').click();
    await vi.waitFor(() => expect(v.el.textContent).toContain("MarketNewsAPI did not answer"));
  });
});

describe("Setup: the SEC email and the sources not wired in", () => {
  it("saves, shows back masked and removes the email; says Tiingo and FMP are not used and ask nothing", async () => {
    const calls = answer({
      "/api/setup/sec-email/remove": { saved: true },
      "/api/setup/sec-email": { saved: true, sec_email: "r•••@e•.org" },
    });
    const root = secCard({ may_send_secrets: true, finnhub_key: "not set", sec_email: null });
    document.body.append(root);
    expect(root.textContent).toContain("sent only to sec.gov, shown masked");
    expect(root.textContent).toContain("not set: the SEC is asked nothing");
    expect(root.textContent).toContain("off until contact email is set");
    expect(root.textContent).toContain("Form 4, 8-K and 13D/13G");
    expect(root.textContent).not.toContain("nothing of it is kept here");
    const none = notUsed();
    expect(none.hasAttribute("open")).toBe(false);
    expect(none.querySelector("summary")?.textContent).toBe("Not used");
    expect(none.textContent).toContain("Tiingo: not used.");
    expect(none.textContent).toContain("FMP: not used.");
    expect(none.querySelector("input, button, form")).toBeNull();
    expect(root.textContent).not.toContain("wired in");
    expect(root.textContent).not.toContain("not ready yet");
    expect(root.querySelector("h2")?.textContent).toMatch(/^SEC filings/);
    expect(root.textContent).not.toContain("SEC, Finnhub");
    expect(root.textContent).not.toContain("with Bigdata.com's");
    const input = root.querySelector("input[type=email]") as HTMLInputElement;
    expect(input.getAttribute("aria-label")).toBe("Contact email for the SEC");
    input.value = "reader@example.org";
    (root.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    await settle();
    expect(calls[0]).toEqual({ method: "POST", path: "/api/setup/sec-email", body: { email: "reader@example.org" } });
    expect(input.value).toBe("");
    expect(root.textContent).toContain("r•••@e•.org");
    expect(root.textContent).not.toContain("reader@");
    const remove = [...root.querySelectorAll("button")].find((b) => b.textContent === "Remove") as HTMLButtonElement;
    expect(remove.hidden).toBe(false);
    remove.click();
    await settle();
    await settle();
    expect(calls[1].path).toBe("/api/setup/sec-email/remove");
    expect(root.textContent).toContain("not set: the SEC is asked nothing");
    root.remove();
  });
});

describe("Setup: the offering alerts line is the backend's own", () => {
  it("says off and why when an email is set but the Scanner is Off, and on only when active", async () => {
    const off = { active: false, why: "off: the Scanner is switched Off", schedule: "every 5 min" };
    const root = secCard({ may_send_secrets: true, sec_email: "r•••@e•.org", offering_alerts: off });
    expect(root.textContent).toContain("off: the Scanner is switched Off");
    expect(root.textContent).not.toContain("on for held");
    const on = { active: true, why: "on for held and watched stocks", schedule: "every 5 min" };
    const live = secCard({ may_send_secrets: true, sec_email: "r•••@e•.org", offering_alerts: on });
    expect(live.textContent).toContain("on for held and watched stocks (every 5 min)");
    const kind = secCard({
      may_send_secrets: true,
      sec_email: "r•••@e•.org",
      offering_alerts: { active: false, why: "off: OFFERING chip is switched off on Scanner alerts" },
    });
    expect(kind.textContent).toContain("OFFERING chip is switched off");
    const answerCalls = answer({ "/api/setup/sec-email": { saved: true, sec_email: "r•••@e•.org", offering_alerts: off } });
    const fresh = secCard({ may_send_secrets: true, sec_email: null });
    (fresh.querySelector("input[type=email]") as HTMLInputElement).value = "reader@example.org";
    (fresh.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    await settle();
    expect(answerCalls.length).toBe(1);
    expect(fresh.textContent).toContain("off: the Scanner is switched Off");
  });
});

describe("Setup: Finnhub's key box", () => {
  it("is typed once like Bigdata.com's, emptied as it is sent, tested in words, and shows only set or not set", async () => {
    const status = {
      may_send_secrets: true,
      bigdata_key: "not set",
      finnhub_key: "set",
      logins: { finnhub: { name: "finnhub", state: "saved", why: "Test has not been run since it was saved" } },
    };
    const calls = answer({
      "/api/setup/vendor/test": { ok: true, detail: "Finnhub answered: 42 market headlines on this key" },
      "/api/setup/vendor": { saved: true },
      "/api/setup/status": status,
    });
    const root = vendorCard({ may_send_secrets: true, finnhub_key: "not set", logins: { finnhub: { name: "finnhub", state: "not_set" } } }, "finnhub");
    document.body.append(root);
    expect(root.querySelector("h2")?.textContent).toMatch(/^Finnhub/);
    const box = root;
    const input = box.querySelector('input[aria-label="Finnhub API key"]') as HTMLInputElement;
    expect(input.type).toBe("password");
    input.value = "made-up-finnhub-0001";
    (box.querySelector("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    await settle();
    expect(calls[0]).toEqual({ method: "POST", path: "/api/setup/vendor", body: { vendor: "finnhub", key: "made-up-finnhub-0001" } });
    expect(input.value).toBe("");
    await settle();
    expect(root.textContent).not.toContain("made-up-finnhub");
    expect(root.textContent).toContain("SAVED · NOT CONFIRMED");
    const test = [...box.querySelectorAll("button")].find((b) => b.textContent === "Test") as HTMLButtonElement;
    test.click();
    await settle();
    await settle();
    expect(calls.find((c) => c.path === "/api/setup/vendor/test")?.body).toEqual({ vendor: "finnhub" });
    expect(root.textContent).toContain("Finnhub answered: 42 market headlines on this key");
    root.remove();
  });
});

describe("Setup: what each news source brings", () => {
  it("puts each source's line first, then its numbers, each naming its source", async () => {
    answer({
      "/api/news/scoreboard": {
        sources: [
          {
            code: "FINNHUB",
            name: "Finnhub (company news for your symbols, and the market's)",
            line: "Finnhub: 212 headlines this week, 31 on your symbols, 9 that nobody else had, 4 you opened.",
            src: "table news_items, source FINNHUB",
            lead_minutes: 3.5,
            lead_stories: 12,
            windows: [
              { days: 1, brought: 30, mine: 5, first: 2, summaries: 28, stories: 0, opens: 1, calls: 140, errors: 0 },
              { days: 7, brought: 212, mine: 31, first: 9, summaries: 200, stories: 0, opens: 4, calls: 900, errors: 2 },
              { days: 30, brought: 600, mine: 80, first: 20, summaries: 580, stories: 0, opens: 9, calls: 3000, errors: 5 },
            ],
          },
        ],
        how: { same_story: "rough" },
      },
    });
    const root = scoreboardPanel();
    await settle();
    await settle();
    const p = root.querySelector("p") as HTMLElement;
    expect(p.textContent).toBe("Finnhub: 212 headlines this week, 31 on your symbols, 9 that nobody else had, 4 you opened.");
    expect(root.querySelectorAll("tbody tr").length).toBe(3);
    expect(root.textContent).toContain("+3.5 min (12)");
    expect(root.textContent).toContain("900");
  });

  it("shows exact headline counts and marks capped sample statistics as at least", async () => {
    answer({
      "/api/news/scoreboard": {
        capped: true,
        capped_at: 50000,
        sources: [
          {
            code: "NASDAQ-HALTS",
            name: "Halts",
            line: "Halts: 1200 headlines this week, at least 0 on your symbols, at least 0 that nobody else had, 0 you opened.",
            src: "table news_items, source NASDAQ-HALTS",
            lead_minutes: 2.0,
            lead_stories: 4,
            lead_capped: true,
            windows: [
              { days: 1, brought: 1200, mine: 0, first: 0, capped: true, mine_capped: true, first_capped: true, summaries: 0, stories: 0, opens: 0 },
              { days: 7, brought: 1200, mine: 0, first: 0, capped: true, mine_capped: true, first_capped: true, summaries: 0, stories: 0, opens: 0 },
              { days: 30, brought: 1200, mine: 0, first: 0, capped: true, mine_capped: true, first_capped: true, summaries: 0, stories: 0, opens: 0 },
            ],
          },
        ],
        how: { same_story: "rough" },
      },
    });
    const root = scoreboardPanel();
    await settle();
    await settle();
    expect(root.querySelector("p")?.textContent).toContain("1200 headlines this week, at least 0 on your symbols, at least 0 that nobody else had");
    const cells = [...root.querySelectorAll("tbody tr:first-child td")].map((td) => td.textContent);
    expect(cells.slice(0, 5)).toEqual(["Halts", "1", "1200", "at least 0", "at least 0"]);
    expect(cells[10]).toBe("+2 min (at least 4)");
  });
});

describe("News: a headline's symbols", () => {
  it("leaves the symbol out in a list about that one alone, and names all of them otherwise", () => {
    const of = (symbols: string[], about?: string | null) =>
      [headlineRow({ id: 1, source: "ALPACA", headline: "H", symbols }, undefined, false, about), moomooRow({ kind: "news", headline: "H", symbols }, () => {}, about)].map((li) => li.querySelector(".sym")?.textContent ?? "");
    expect(of(["ABCD"], "ABCD")).toEqual(["", ""]);
    expect(of(["ABCD"], null)).toEqual([" · ABCD", " · ABCD"]);
    expect(of(["EFGH"], "ABCD")).toEqual([" · EFGH", " · EFGH"]);
    expect(of(["ABCD", "EFGH"], "ABCD")).toEqual([" · ABCD EFGH", " · ABCD EFGH"]);
    // The row's "⋯" is about every stock the headline names, and is not there for one that names none.
    const more = (symbols: string[]) => headlineRow({ id: 1, source: "ALPACA", headline: "H", symbols }, undefined, false).querySelector(".askj-more")?.getAttribute("aria-label");
    expect([more(["ABCD", "EFGH"]), more([])]).toEqual(["ABCD, EFGH: more", undefined]);
  });
});

describe("News: newest or oldest first", () => {
  it("lists newest first; the order button flips to oldest first and back", async () => {
    const { newsView } = await import("../src/news");
    const { setEventSourceFactory, stopNewsStream } = await import("../src/newsstream");
    setEventSourceFactory(() => ({ onerror: null, addEventListener() {}, close() {} }));
    const item = (id: number, at: string) => ({ id, published_at: at, source: "SEC", headline: `H${id}`, symbols: [], topics: [], src: "t" });
    answer({ "/api/news": { my_symbols: [], sources: [], items: [item(3, "2026-12-06T15:00:00Z"), item(2, "2026-12-06T14:00:00Z"), item(1, "2026-12-06T13:00:00Z")] } });
    const v = newsView({ filter: "all" });
    document.body.append(v.el);
    await v.refresh();
    const heads = () => [...v.el.querySelectorAll("ul.news li")].map((li) => li.textContent!.match(/H\d/)![0]);
    expect(heads()).toEqual(["H3", "H2", "H1"]);
    const btn = v.el.querySelector<HTMLButtonElement>("button[data-news-order]")!;
    btn.click();
    expect(heads()).toEqual(["H1", "H2", "H3"]);
    expect(btn.textContent).toBe("OLDEST ▲");
    btn.click();
    expect(heads()).toEqual(["H3", "H2", "H1"]);
    v.stop();
    stopNewsStream();
    setEventSourceFactory(null);
    v.el.remove();
  });
});
