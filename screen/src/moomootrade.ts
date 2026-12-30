import { askYes } from "./asknow";
import { get, post, errorOf } from "./api";
import { h, num, clear, hint, panel, note } from "./ui";
import { clock } from "./fmt";
import { say } from "./notices";
import { toggle } from "./toggle";
import { tapButtons, type Proof } from "./keys";

const LIVE = "/api/moomoo/live/trading";

/** "from no limit to $X" or "from $A to $B": the confirm names both amounts. */
export function capAsk(was: number | null, dollars: number): string {
  return `Set the Moomoo LIVE buy limit from ${was === null ? "no limit" : "$" + was} to $${dollars}? REAL MONEY.`;
}

/** MOOMOO LIVE TRADING and the LIVE BUY limit: plain settings on this card. */
export function moomooLiveRows(): HTMLElement {
  const body = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  const load = async () => {
    const r = await get(LIVE);
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    const d = r.data ?? {};
    const was: number | null = typeof d.cap === "number" ? d.cap : null;
    const capIn = h("input", { type: "number", min: "1", step: "1", value: was === null ? "" : String(was), "aria-label": "Moomoo LIVE buy limit in dollars" }) as HTMLInputElement;
    const capPw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password to set or raise the Moomoo limit" }) as HTMLInputElement;
    const setCap = async (proof?: Proof) => {
      const raw = capIn.value.trim();
      const dollars = Number(raw);
      if (!raw || !/^\d+$/.test(raw) || !capIn.validity.valid || !Number.isSafeInteger(dollars) || dollars < 1) {
        return clear(msg, note("The limit is a whole number of dollars, 1 or more.", "bad"));
      }
      if (dollars === was) return clear(msg, note(`The limit is already $${was}.`, "warn"));
      const raise = was === null || dollars > was;
      if (raise && !(await askYes(capAsk(was, dollars)))) return;
      const r1 = await post("/api/moomoo/live/cap", raise ? { dollars, from: was, confirm: true, ...(proof ?? { password: capPw.value }) } : { dollars });
      capPw.value = "";
      const e = errorOf(r1);
      clear(msg, note(e ?? `Moomoo LIVE buy limit is now $${r1.data?.cap}.`, e ? "bad" : "good"));
      void load();
    };
    const setBtn = h("button", { type: "button", class: "real" }, "Set limit");
    setBtn.addEventListener("click", () => void setCap());
    const capLine = h(
      "p",
      {},
      num(was === null ? "Buy limit: not set" : `Buy limit: $${was}`, String(d.cap_src ?? "")),
      " ",
      capIn,
      " ",
      setBtn,
      " ",
      capPw,
      tapButtons("moomoo_live_cap_raise", (p) => setCap(p), msg),
    );
    if (d.on) {
      const off = toggle({
        name: "Moomoo LIVE trading",
        label: "Moomoo LIVE trading",
        on: true,
        real: true,
        onToggle: async () => {
          const r1 = await post(LIVE, { on: false });
          const e = errorOf(r1);
          clear(msg, note(e ?? "Moomoo LIVE trading is off.", e ? "bad" : "good"));
          await load();
        },
      });
      return clear(body, h("p", {}, off), capLine);
    }
    const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password for Moomoo LIVE" }) as HTMLInputElement;
    const on = h("button", { type: "button", class: "real" }, "Turn on");
    const turnOn = async (proof?: Proof) => {
      if (!(await askYes("Turn Moomoo LIVE trading on? REAL MONEY."))) return;
      const r1 = await post(LIVE, { on: true, confirm: true, ...(proof ?? { password: pw.value }) });
      pw.value = "";
      const e = errorOf(r1);
      clear(msg, note(e ?? "Moomoo LIVE trading is on.", e ? "bad" : "good"));
      if (r1.status === 403 || r1.status === 429) return pw.focus();
      await load();
    };
    on.addEventListener("click", () => void turnOn());
    clear(
      body,
      h("p", {}, toggle({ name: "Moomoo LIVE trading", label: "Moomoo LIVE trading", on: false, real: true, onToggle: () => pw.focus() })),
      h("p", {}, pw, " ", on, tapButtons("moomoo_live_on", turnOn, msg)),
      capLine,
    );
  };
  void load();
  return h(
    "div",
    { class: "mm-live" },
    h(
      "p",
      {},
      hint(
        "MOOMOO LIVE TRADING is off after install. On needs the live key, a good Test listing a US-stock account, your screen password (or a key) and a confirm; off is one tap. The buy limit is empty after install and every Moomoo LIVE buy is refused until you set it; setting or raising it needs your password and a confirm naming both amounts, lowering is one tap. Sales are never stopped by it. No order is sent from here.",
        "Moomoo LIVE",
      ),
    ),
    body,
    msg,
  );
}

export function ageLine(a: any, src: string): HTMLElement {
  if (!a || a.state === "unknown") return h("div", { class: "muted" }, "Age: not known (no id entered through the program)");
  const words = `Age: ${a.age_days} of 30 days (id entered ${a.entered})`;
  if (a.state === "expired") return h("div", { class: "bad" }, num(`${words}: past its 30 days, make a new one`, src));
  if (a.state === "renew") return h("div", { class: "warn" }, num(`${words}: ${a.days_left} days left, make a new one soon`, src));
  return h("div", {}, num(words, src));
}

function accountsList(t: any): HTMLElement | null {
  const list = Array.isArray(t?.accounts) ? t.accounts : [];
  if (!list.length) return null;
  const src = t.src ?? "the store's moomoo_trade_live_test mark";
  const groups: string[] = Array.isArray(t?.groups) ? t.groups.map(String) : [];
  return h(
    "div",
    {},
    ...list.map((a: any) =>
      h("div", { class: a.usable ? "" : "muted" }, num([a.id, a.kind, a.markets].filter((x) => x !== undefined && x !== null && x !== "").map(String).join(" · "), src)),
    ),
    ...groups.map((g) => h("div", { class: "muted" }, g)),
  );
}

function liveState(l: any): string {
  if (l.present) return "present";
  return l.pem_only ? "no AppKey id yet" : "missing";
}

function nextStep(l: any): HTMLElement | null {
  if (l.present) return null;
  if (l.pem_only) return h("div", { class: "warn" }, "Next: station moomoo-trade-key id live (the id on standard input)");
  return h("div", { class: "warn" }, `Make it with: station moomoo-trade-key new live (it goes in ${String(l.dir ?? "")})`);
}

/** Setup's TRADE KEY card: the live key present or missing, its age, and Test. */
export function moomooTradePanel(): HTMLElement {
  const body = h("div", {});
  const out = h("div", { class: "muted" });
  const btn = h("button", { type: "button" }, "Test") as HTMLButtonElement;
  const paint = (s: any) => {
    const l = s?.live ?? {};
    const p = s?.paper ?? null;
    const t = l.tested ?? null;
    clear(
      body,
      h("div", { class: l.present ? "" : "warn" }, `Live key: ${liveState(l)}`),
      nextStep(l),
      l.present ? ageLine(l.age, s?.src ?? "") : null,
      t ? h("div", {}, num(`Last tested ${clock(t.at)}: ${String(t.words ?? "")}`, t.src ?? "the store's moomoo_trade_live_test mark")) : h("div", { class: "warn" }, "Not tested yet"),
      t ? accountsList(t) : null,
      p ? h("div", { class: "muted" }, `Paper key: in ${String(p.dir ?? "")}, not used`) : null,
    );
    btn.disabled = !l.present;
    if (l.present && l.age?.state === "renew") say("moomoo.key-ends", `The Moomoo key ends in ${l.age.days_left} days: make a new one soon.`, { show: false });
  };
  const load = async () => {
    const r = await get("/api/moomoo/trade-key");
    const err = errorOf(r);
    if (err) return clear(body, h("div", { class: "bad" }, `The trade key could not be read: ${err}`));
    paint(r.data);
  };
  btn.addEventListener("click", async () => {
    btn.disabled = true;
    clear(out, "Asking Moomoo…");
    const r = await post("/api/moomoo/trade-test");
    const err = errorOf(r);
    clear(out, err ? h("span", { class: "bad" }, err) : h("span", { class: r.data?.ok ? "good" : "bad" }, String(r.data?.words ?? "")));
    await load();
  });
  void load();
  return panel(
    "Trade key",
    hint("Moomoo's live trade key, kept apart from the market-data key (~/moomoo-trade-key/live by default). It lasts 30 days; this card warns 5 days before. Test is one read of the live accounts list; each account shows its type and the last 4 digits of its id. The Accounts page reads each US account's money with it. No orders are sent from here.", "Trade key"),
    body,
    h("div", {}, btn),
    out,
    moomooLiveRows(),
  );
}
