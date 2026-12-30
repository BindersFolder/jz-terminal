import { get, post, errorOf } from "./api";
import { h, note, num, clear } from "./ui";
import { tapButtons } from "./keys";

export type Say = { text: string; kind: "info" | "warn" | "bad" | "good" };
type Again = (say?: Say) => Promise<void>;

export async function readHand(): Promise<any | string> {
  const v = await get("/api/options/hand");
  return errorOf(v) ?? v.data;
}

export function nyIso(day: string, hhmm: string): string | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(hhmm.trim());
  const d = /^(\d{4})-(\d{2})-(\d{2})$/.exec(day);
  if (!m || !d || Number(m[1]) > 23 || Number(m[2]) > 59) return null;
  const guess = Date.UTC(Number(d[1]), Number(d[2]) - 1, Number(d[3]), Number(m[1]), Number(m[2]));
  const parts = new Intl.DateTimeFormat("en-US", { timeZone: "America/New_York", hourCycle: "h23", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" }).formatToParts(new Date(guess));
  const p = (t: string) => Number(parts.find((x) => x.type === t)?.value);
  const shown = Date.UTC(p("year"), p("month") - 1, p("day"), p("hour"), p("minute"));
  return new Date(guess + (guess - shown)).toISOString().replace(/\.\d{3}Z$/, "Z");
}

export function missedBody(order: any, f: { contracts: string; price: string; commission: string; time: string; exec_id: string }): Record<string, unknown> | string {
  const contracts = Number(f.contracts);
  const price = Number(f.price);
  const commission = Number(f.commission);
  if (!Number.isInteger(contracts) || contracts < 1) return "Contracts: a whole number of 1 or more.";
  if (!(price > 0)) return "Price: the price IBKR's app shows for the fill.";
  if (!(commission >= 0)) return "Commission: what IBKR's app shows, 0 or more.";
  const at = nyIso(order.day, f.time);
  if (!at) return "Time: as 10:31, New York, the time IBKR's app shows.";
  const b: Record<string, unknown> = { order_ref: order.order_ref, contracts, price, commission, filled_at: at };
  if (f.exec_id.trim()) b.exec_id = f.exec_id.trim();
  return b;
}

function versions(v: any): HTMLElement {
  const hand = Array.isArray(v.hand) ? v.hand : [v.hand];
  const cols = [...hand.map((x: any) => ["Booked by hand", x]), ["IBKR's execution", v.ibkr]].filter(([, x]) => x);
  const row = (name: string, key: string) => h("tr", {}, h("th", {}, name), ...cols.map(([, x]: any) => h("td", {}, x[key] === undefined ? "" : num(String(x[key]), x.src))));
  return h(
    "table",
    { class: "hand-versions" },
    h("tr", {}, h("th", {}, ""), ...cols.map(([t]: any) => h("th", {}, t))),
    row("Id", "id"),
    row("Contracts", "contracts"),
    row("Price", "price"),
    row("Commission", "commission"),
    row("Time", "time"),
  );
}

export function confirmBox(pv: any, again: Again): HTMLElement {
  const s = pv.shown ?? {};
  const said = h("div", { "aria-live": "polite" });
  const box = h("div", { class: "hand-confirm", role: "group", "aria-label": s.title ?? "Confirm" });
  box.append(h("h4", {}, pv.live ? `${s.title} · LIVE` : s.title));
  for (const l of s.lines ?? []) box.append(h("p", {}, l));
  if (s.versions) box.append(versions(s.versions));
  if (s.counts) box.append(h("p", {}, num(s.counts.words, s.counts.src)));
  const pw = pv.need_proof ? (h("input", { type: "password", autocomplete: "current-password", "aria-label": "Your screen password" }) as HTMLInputElement) : null;
  const ok = h("button", { type: "button", class: "go" }, "Confirm") as HTMLButtonElement;
  const send = async (proof?: Record<string, unknown>) => {
    ok.disabled = true;
    const r = await post(pv.confirm_path, { confirm_id: pv.confirm_id, ...(proof ?? {}) });
    if (pw) pw.value = "";
    ok.disabled = false;
    if (r.status === 403) return void clear(said, note(errorOf(r) ?? "Not the proof: nothing changed.", "bad"));
    const e = errorOf(r);
    if (e) return again({ text: `Not done: ${e}`, kind: "bad" });
    if (r.data.need_proof) return void clear(said, note(r.data.said, "warn"));
    return again({ text: r.data.said, kind: r.data.ok ? "good" : "bad" });
  };
  ok.addEventListener("click", () => void send(pw && pw.value ? { password: pw.value } : undefined));
  const no = h("button", { type: "button" }, "Cancel");
  no.addEventListener("click", () => box.remove());
  if (pw) box.append(h("label", {}, "Password ", pw), tapButtons(pv.proof_action, (p) => send(p as any), said));
  box.append(h("div", { class: "row" }, ok, no), said);
  return box;
}

async function previewInto(slot: HTMLElement, path: string, body: unknown, again: Again): Promise<void> {
  const r = await post(path, body);
  const e = errorOf(r);
  if (e) return again({ text: `Not shown: ${e}`, kind: "bad" });
  if (!r.data.ok) return again({ text: r.data.said, kind: "warn" });
  clear(slot, confirmBox(r.data, again));
}

function missedForm(o: any, slot: HTMLElement, again: Again): HTMLElement {
  const order = o.order;
  const box = (name: string, value = "") => h("input", { "aria-label": name, value, size: 8 }) as HTMLInputElement;
  const n = box("Contracts", String(order.contracts));
  const p = box("Price");
  const c = box("Commission");
  const t = box("Time");
  const x = box("IBKR's id");
  const said = h("div", { "aria-live": "polite" });
  const go = h("button", { type: "button", class: "go" }, "Preview");
  go.addEventListener("click", () => {
    const b = missedBody(order, { contracts: n.value, price: p.value, commission: c.value, time: t.value, exec_id: x.value });
    if (typeof b === "string") return void clear(said, note(b, "warn"));
    void previewInto(slot, o.preview, b, again);
  });
  return h(
    "div",
    { class: "hand-form" },
    h("p", {}, `${order.order_ref}: ${order.side} · LIMIT ${Number(order.limit).toFixed(2)} · ${order.day}`),
    h("label", {}, "Contracts ", n),
    h("label", {}, "Price ", p),
    h("label", {}, "Commission ", c),
    h("label", {}, "Time (New York) ", t),
    h("label", {}, "IBKR's id ", x),
    go,
    said,
  );
}

function buttons(offers: any[], slot: HTMLElement, again: Again): HTMLElement {
  const wrap = h("div", { class: "row hand-offers" });
  for (const o of offers) {
    const b = h("button", { type: "button", class: "mini" }, o.label);
    b.addEventListener("click", () => {
      if (o.act === "missed-fill") return void clear(slot, missedForm(o, slot, again));
      void previewInto(slot, o.preview, o.args, again);
    });
    wrap.append(b);
  }
  return wrap;
}

export function handRows(d: any, again: Again): HTMLElement[] {
  const out: HTMLElement[] = [];
  const item = (words: HTMLElement, offers: any[], instead: string | null | undefined, cls: string) => {
    const slot = h("div", { class: "hand-slot" });
    out.push(h("div", { class: cls }, words, offers.length ? buttons(offers, slot, again) : null, instead ? note(instead, "warn") : null, slot));
  };
  for (const x of d.halts ?? []) item(num(x.words, x.src, "bad"), x.offers ?? [], x.instead, "hand-halt");
  if (d.undo) item(h("p", {}, "Your last My trade (option)"), [d.undo], null, "hand-undo");
  for (const t of d.take_backs ?? []) item(h("p", {}, t.words ?? t.args.exec_id), [t], null, "hand-back");
  for (const g of d.gone_buys ?? []) item(num(g.words, g.src), g.offers ?? [], g.instead, "hand-gone");
  return out;
}
