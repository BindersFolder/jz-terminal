import { askYes } from "../asknow";
import { get, post, errorOf, type Reply } from "../api";
import { tapButtons, type Proof } from "../keys";
import { h, num, hint, panelHint, note, field, clear } from "../ui";
import { clock } from "../fmt";
import { boxSlot } from "./setup";
import { alpacaAccountTest, alpacaLivePanel, alpacaTradingSwitch } from "./alpacaticket";
import { toggle } from "../toggle";
import { webullAccountTest, webullLivePanel, webullTradingSwitch } from "./webullticket";

export const OUTSIDE = ["bigdata", "finnhub", "sec", "wirealpha", "marketnews", "alpaca", "moomoo"];
export const isOutside = (p: any) => OUTSIDE.includes(p?.kind);

export type Switches = {
  list: () => any[];
  set: (ps: any[]) => void;
  on: (draw: (ps: any[]) => void) => void;
  flip: (p: any, msg: HTMLElement) => Promise<void>;
};

export function newsSwitches(first: any[]): Switches {
  let list = first;
  const draws: ((ps: any[]) => void)[] = [];
  const set = (ps: any[]) => {
    list = ps;
    for (const d of draws) d(list);
  };
  return {
    list: () => list,
    set,
    on: (draw) => {
      draws.push(draw);
      draw(list);
    },
    flip: async (p, msg) => {
      const r = await post("/api/setup/news", { code: p.code, on: !p.on });
      const e = errorOf(r);
      if (e) return clear(msg, note(e, "bad"));
      clear(msg);
      set(r.data.news_providers ?? []);
    },
  };
}

const unread = (p: any) => /^(off until switched on|switched off on Setup)/.test(String(p.detail ?? ""));
export const failing = (p: any) => Boolean((p.on && p.state !== "ok" && !unread(p)) || p.delete_failed);

export function switchButton(p: any, sw: Switches, msg: HTMLElement): HTMLElement {
  const bad = failing(p);
  return toggle({ name: `${p.code} news`, on: Boolean(p.on), failing: bad, title: bad ? String(p.detail || p.state || "") : null, onToggle: () => void sw.flip(p, msg) });
}

export function readWords(p: any): string {
  return p.on ? (p.state === "ok" ? `${p.items ?? 0} new headlines on the last read` : String(p.detail || p.state)) : "off";
}

function newsLine(code: string, sw: Switches, msg: HTMLElement, keyWorks?: { name: string; now: () => boolean; words?: string }) {
  const state = h("p", { class: "src-state" });
  const toggle = h("div", { class: "row src-switch" });
  const draw = (ps: any[]) => {
    const p = ps.find((x) => x.code === code);
    if (!p) {
      clear(state);
      return clear(toggle);
    }
    state.classList.toggle("failing", failing(p));
    clear(
      state,
      h("span", { class: "label" }, "News "),
      num(readWords(p), p.src),
      p.delete_failed ? h("span", { class: "bad src-delete" }, ` · ${p.delete_failed}`) : null,
      p.credits_today != null ? h("span", { class: "dim" }, " · ", num(`${p.credits_today} credits today · ${p.credits_month} this month${p.query_units_month ? ` · ${p.query_units_month} query units before credits` : ""}`, p.credits_src)) : null,
    );
    const told = keyWorks && !p.on && keyWorks.now() ? h("span", { class: "src-off" }, keyWorks.words ?? `The key works. ${keyWorks.name} news is OFF. Turn it on here:`) : null;
    clear(toggle, h("span", { class: "label" }, "News"), " ", told, told ? " " : null, switchButton(p, sw, msg));
  };
  sw.on(draw);
  return { state, toggle, redraw: () => draw(sw.list()) };
}

export function moomooNewsCard(sw: Switches): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const state = h("p", { class: "src-state" });
  const row = h("div", { class: "row src-switch" });
  sw.on((ps) => {
    const p = ps.find((x) => x.code === "MOOMOO");
    if (!p) {
      clear(state);
      return clear(row);
    }
    state.classList.toggle("failing", failing(p));
    const s = p.searches ?? {};
    clear(
      state,
      h("span", { class: "label" }, "Last "),
      num(p.on ? `${String(p.detail ?? "")}${p.checked_at ? ` (${clock(p.checked_at)})` : ""}` : "off", p.src),
      h("span", { class: "dim" }, " · ", num(`${s.used ?? 0} of ${s.ceiling ?? "—"} searches this minute${s.cooling_s ? `, held ${s.cooling_s}s by Moomoo` : ""}`, "this program's own pace for Moomoo's news search")),
    );
    clear(row, h("span", { class: "label" }, "News"), " ", switchButton(p, sw, msg));
  });
  const card = panelHint(
    "Moomoo news",
    "News, notices and research for the symbol in view on the news panel, and ASKJ's moomoo_news when asked. No key. Read when asked, kept 2 minutes, never stored.",
    state,
    row,
    msg,
  );
  card.classList.add("source-card");
  card.dataset.source = "moomoo";
  return card;
}

const VENDORS_HINT =
  "Saved to .env and never shown again. CONNECTED locks the box until DISCONNECT or rejected (401/403).";

type Vendor = "bigdata" | "browserbase" | "finnhub" | "wirealpha" | "marketnews" | "alpaca" | "webull";

const SWITCH_APART = "The key works. The source is OFF until you switch it on.";

const CARD: Record<Vendor, { title: string; line: string; code: string | null; terms?: string; apart?: string }> = {
  bigdata: { title: "Bigdata.com", line: "News and data for ASKJ.", code: "BIGDATA" },
  finnhub: { title: "Finnhub", line: "Company and market news.", code: "FINNHUB" },
  browserbase: { title: "Browserbase", line: "Browser for ASKJ.", code: null },
  wirealpha: {
    title: "WireAlpha press releases",
    line: "PR Newswire, GlobeNewswire, Business Wire, Accesswire.",
    code: "WIREALPHA",
    terms: "Terms: wirealpha.com, Apr 7, 2026 (Trieflow LLC): no resale or redistribution; for your own use.",
    apart: SWITCH_APART,
  },
  marketnews: {
    title: "MarketNewsAPI press releases",
    line: "GlobeNewswire, Business Wire, PR Newswire, ACCESS Newswire, Newsfile.",
    code: "MARKETNEWS",
    apart: SWITCH_APART,
  },
  alpaca: {
    title: "Alpaca news",
    line: "Use your PAPER key. Never a live key here.",
    code: "ALPACA",
    terms: "Terms: Alpaca's, for personal, non-commercial use, shown on your own screen only. With the key removed AND the switch off, its stored headlines are deleted. With the switch left on they stay until they are 30 days old.",
    apart: SWITCH_APART,
  },
  webull: {
    title: "Webull",
    line: "Use your SANDBOX App Key and App Secret. Never a live key here.",
    code: null,
  },
};

const WEBULL_HINT =
  "Sandbox App Key and Secret (saved to .env). Turn WEBULL PAPER TRADING on first, then Test.";

const ALPACA_HINT =
  "Paper Key ID and Secret for Alpaca news (screen only) and the paper ticket when enabled below.";

const WIREALPHA_HINT =
  "When switched on, reads the four press wires every 15 s from 4 AM to 8 PM New York on trading days, else every minute.";

export function vendorCard(s: any, vendor: Vendor, sw: Switches = newsSwitches(s.news_providers ?? []), part: "all" | "news" | "broker" = "all"): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const acct = h("div", { "aria-live": "polite" });
  const secretInput = (label: string) => h("input", { type: "password", autocomplete: "off", spellcheck: "false", "aria-label": label }) as HTMLInputElement;
  const fields = h("div", { class: "fields" });
  let inputs: [string, HTMLInputElement][];
  let body: () => any;
  let said: (x: any) => void;
  if (vendor === "bigdata") {
    const bigKey = secretInput("Bigdata.com API key");
    inputs = [["Bigdata.com key", bigKey]];
    body = () => ({ vendor: "bigdata", key: bigKey.value });
    said = (x) => clear(fields, field("Bigdata.com key", x.bigdata_key ?? "not set"));
  } else if (vendor === "browserbase") {
    const bbKey = secretInput("Browserbase API key");
    const bbProject = secretInput("Browserbase project id (optional)");
    inputs = [["Browserbase key", bbKey], ["Project id", bbProject]];
    body = () => ({ vendor: "browserbase", key: bbKey.value, ...(bbProject.value.trim() ? { project: bbProject.value } : {}) });
    said = (x) => clear(fields, field("Browserbase key", x.browserbase_key ?? "not set"), field("Browserbase project", x.browserbase_project ?? "not set"));
  } else if (vendor === "alpaca") {
    const apId = secretInput("Alpaca Key ID");
    const apSecret = secretInput("Alpaca Secret");
    inputs = [["Key ID", apId], ["Secret", apSecret]];
    body = () => ({ vendor: "alpaca", key: apId.value, secret: apSecret.value });
    said = (x) => clear(fields, field("Key ID", x.alpaca_key ?? "not set"), field("Secret", x.alpaca_secret ?? "not set"));
  } else if (vendor === "webull") {
    const wbKey = secretInput("Webull App Key");
    const wbSecret = secretInput("Webull App Secret");
    inputs = [["App Key", wbKey], ["App Secret", wbSecret]];
    body = () => ({ vendor: "webull", key: wbKey.value, secret: wbSecret.value });
    said = (x) => clear(fields, field("App Key", x.webull_key ?? "not set"), field("App Secret", x.webull_secret ?? "not set"));
  } else if (vendor === "wirealpha") {
    const waKey = secretInput("WireAlpha API key");
    inputs = [["WireAlpha key", waKey]];
    body = () => ({ vendor: "wirealpha", key: waKey.value });
    said = (x) => clear(fields, field("WireAlpha key", x.wirealpha_key ?? "not set"));
  } else if (vendor === "marketnews") {
    const mnKey = secretInput("MarketNewsAPI key");
    inputs = [["MarketNewsAPI key", mnKey]];
    body = () => ({ vendor: "marketnews", key: mnKey.value });
    said = (x) => clear(fields, field("MarketNewsAPI key", x.marketnews_key ?? "not set"));
  } else {
    const fhKey = secretInput("Finnhub API key");
    inputs = [["Finnhub key", fhKey]];
    body = () => ({ vendor: "finnhub", key: fhKey.value });
    said = (x) => clear(fields, field("Finnhub key", x.finnhub_key ?? "not set"));
  }
  said(s);
  let connected = s.logins?.[vendor]?.state === "connected";
  const c = CARD[vendor];
  const news = c.code && part !== "broker" ? newsLine(c.code, sw, msg, { name: c.title, now: () => connected, words: c.apart }) : null;
  if (part === "news") {
    const seen = (e: Event) => {
      if (!card.isConnected) return window.removeEventListener("station:setup-status", seen);
      connected = (e as CustomEvent).detail?.logins?.[vendor]?.state === "connected";
      news?.redraw();
    };
    window.addEventListener("station:setup-status", seen);
  }
  const f = h(
    "form",
    { class: "ticket" },
    ...inputs.map(([l, i]) => h("label", { class: "row" }, `${l} `, i)),
    h("button", { type: "submit", class: "primary", disabled: !s.may_send_secrets }, "Save to .env"),
  );
  const test = h("button", { type: "button" }, "Test");
  const box = boxSlot(s.logins?.[vendor], (x) => x.logins?.[vendor], {
    form: f,
    test,
    disconnected: (res) => {
      if (res?.delete_failed) clear(msg, note(String(res.words || res.delete_failed), "warn"));
    },
    then: (x) => {
      said(x);
      connected = x.logins?.[vendor]?.state === "connected";
      if (Array.isArray(x.news_providers)) sw.set(x.news_providers);
      else news?.redraw();
    },
  });
  f.addEventListener("submit", async (e) => {
    e.preventDefault();
    const r = await post("/api/setup/vendor", body());
    for (const [, i] of inputs) i.value = "";
    const err = errorOf(r);
    clear(msg, err ? note(err, "bad") : note("Saved. Test it.", "good"));
    if (!err) box.refresh();
  });
  let acctSeq = 0;
  const readAcct = async () => {
    const mine = ++acctSeq;
    const a = await (vendor === "webull" ? webullAccountTest() : alpacaAccountTest());
    if (mine === acctSeq) clear(acct, note(a.detail, a.ok ? "good" : "warn"));
  };
  const flipped = () => {
    if (acct.hasChildNodes()) void readAcct();
  };
  test.addEventListener("click", async () => {
    if (vendor === "webull") {
      clear(msg);
      await readAcct();
      box.refresh();
      return;
    }
    const r = await post("/api/setup/vendor/test", { vendor });
    const err = errorOf(r);
    clear(msg, err ? note(err, "bad") : note(r.data.detail, r.data.ok ? "good" : "bad"));
    if (!err && !r.data.wait) box.refresh();
    if (vendor === "alpaca") await readAcct();
  });
  const broker = part !== "news" && (vendor === "alpaca" || vendor === "webull");
  const title = vendor === "alpaca" && part === "broker" ? "Alpaca" : c.title;
  const card = h(
    "section",
    { class: "panel source-card", "data-source": vendor },
    h("h2", {}, title, hint(vendor === "wirealpha" ? WIREALPHA_HINT : vendor === "alpaca" ? ALPACA_HINT : vendor === "webull" ? WEBULL_HINT : VENDORS_HINT, title)),
    h("p", { class: "src-line" }, part === "news" ? "Key and paper trading are under Brokers." : c.line),
    news?.state ?? null,
    ...(part === "news" ? [] : [fields, box.el, h("p", { class: "dim small" }, `CLI: station vendor-key ${vendor}`)]),
    c.terms && part !== "broker" ? h("p", { class: "dim small src-terms" }, c.terms) : null,
    news?.toggle ?? null,
    msg,
    acct,
    broker ? (vendor === "alpaca" ? alpacaTradingSwitch(flipped) : webullTradingSwitch(flipped)) : null,
    broker && vendor === "alpaca" ? alpacaLivePanel() : null,
    broker && vendor === "webull" ? webullLivePanel() : null,
    broker ? cryptoPanel(vendor as "alpaca" | "webull") : null,
  );
  return card;
}

export const CRYPTO_HINT =
  "Coins on the F3 ticket, one switch per mode. Off after install; on needs your screen password or key, off is one tap. Off stops coin buys only: a sale of coins held still goes. The ticket's own limits apply.";

/** What Off answered: off only when read back off, and any coin Send already taken, which may still go. */
function offSaid(r: Reply, label: string, name: string): HTMLElement {
  const err = errorOf(r);
  if (err) return note(err, "bad");
  if (r.data?.on !== false) return note(`${label} did not read back as off: look again.`, "bad");
  const n = r.data?.sending;
  const off = `${label} is off: coin buys stop; a sale of coins held still goes.`;
  if (typeof n !== "number") return note(`${off} Whether a coin Send is still going could not be read.`, "warn");
  if (n > 0) return note(`${off} ${n} coin Send${n === 1 ? "" : "s"} already taken may still reach ${name}.`, "warn");
  return note(off, "good");
}

/** The crypto switches of one ticket, paper and LIVE, each on only with the screen password or a key. */
export function cryptoPanel(ticket: "alpaca" | "webull"): HTMLElement {
  const name = ticket === "alpaca" ? "Alpaca" : "Webull";
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const load = async () => {
    const r = await get("/api/crypto/trading");
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    const row = (live: boolean) => {
      const mode = live ? "live" : "paper";
      const s = r.data?.[ticket]?.[mode];
      const label = `${name} ${live ? "LIVE" : "paper"} crypto`;
      if (s?.on === true) {
        const off = toggle({
          name: label,
          label,
          on: true,
          real: live,
          onToggle: async () => {
            const r1 = await post("/api/crypto/trading", { ticket, live, on: false });
            clear(msg, offSaid(r1, label, name));
            await load();
          },
        });
        return h("p", { class: "crypto-row" }, off);
      }
      const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": `Screen password for ${label}` }) as HTMLInputElement;
      const turnOn = async (proof?: Proof) => {
        if (!(await askYes(`Turn ${label} on?${live ? " REAL MONEY." : ""}`))) return;
        const r1 = await post("/api/crypto/trading", { ticket, live, on: true, confirm: true, ...(proof ?? { password: pw.value }) });
        pw.value = "";
        clear(msg, note(errorOf(r1) ?? `${label} is on.`, errorOf(r1) ? "bad" : "good"));
        if (r1.status === 403 || r1.status === 429) return pw.focus();
        await load();
      };
      const on = h("button", { type: "button", class: live ? "real" : "" }, "Turn on");
      on.addEventListener("click", () => void turnOn());
      return h(
        "p",
        { class: "crypto-row" },
        toggle({ name: label, label, on: false, real: live, onToggle: () => pw.focus() }),
        " ",
        pw,
        " ",
        on,
        tapButtons(`${ticket}_crypto_${mode}_on`, turnOn, msg),
      );
    };
    clear(body, row(false), row(true));
  };
  void load();
  return h("div", { class: "crypto-switch", "data-ticket": ticket }, h("h3", {}, `${name} crypto`, hint(CRYPTO_HINT, `${name} crypto`)), body, msg);
}

export function secCard(s: any, sw: Switches = newsSwitches(s.news_providers ?? [])): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const shown = h("div", { class: "fields" });
  const email = h("input", { type: "email", autocomplete: "off", spellcheck: "false", "aria-label": "Contact email for the SEC" }) as HTMLInputElement;
  const remove = h("button", { type: "button" }, "Remove");
  const said = (e: string | null, off?: { active?: boolean; why?: string; schedule?: string }) => {
    const line = off?.why
      ? off.active
        ? `${off.why} (${off.schedule ?? "every 5 min"})`
        : off.why
      : e
        ? h("span", { class: "warn" }, "state not read: reload Setup")
        : "off until contact email is set";
    clear(
      shown,
      field("SEC contact email", e ?? "not set: the SEC is asked nothing"),
      field("Offering alerts", line),
    );
    remove.hidden = !e;
  };
  said(s.sec_email ?? null, s.offering_alerts);
  const form = h(
    "form",
    { class: "ticket" },
    h("label", { class: "row" }, "Contact email ", email),
    h("button", { type: "submit", class: "primary", disabled: !s.may_send_secrets }, "Save"),
    remove,
  ) as HTMLFormElement;
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const r = await post("/api/setup/sec-email", { email: email.value });
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    email.value = "";
    said(r.data.sec_email, r.data.offering_alerts);
    clear(msg, note("Saved. Switch SEC on below to read filings.", "good"));
  });
  remove.addEventListener("click", async () => {
    const r = await post("/api/setup/sec-email/remove", {});
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    said(null, r.data.offering_alerts);
    clear(msg, note("Removed. The SEC is asked nothing.", "good"));
  });
  const news = newsLine("SEC", sw, msg);
  const sec = panelHint(
    "SEC filings",
    "Contact email is required by sec.gov (sent only to sec.gov, shown masked). Polls EDGAR Form 4, 8-K and 13D/13G for held and watched stocks.",
    h("p", { class: "src-line" }, "Insider trades and company events for held/watched stocks."),
    news.state,
    shown,
    form,
    news.toggle,
    msg,
  );
  sec.classList.add("source-card");
  sec.dataset.source = "sec";
  return sec;
}

export function notUsed(): HTMLElement {
  const line = (name: string, words: string) => h("p", {}, h("b", {}, name), `: ${words}`);
  return h(
    "details",
    { class: "not-used" },
    h("summary", {}, "Not used"),
    line("Tiingo", "not used."),
    line("FMP", "not used."),
  );
}
