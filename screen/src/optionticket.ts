import { get, post, errorOf } from "./api";
import { h, clear, note, panelHint, num } from "./ui";
import { params, setTitle } from "./windows";
import { tapButtons } from "./keys";
import { CancelCells, type CancelAsk } from "./cancelcells";

export interface OptionRow {
  underlying: string;
  expiry: string;
  strike: number;
  right: "C" | "P";
  root: string;
}

export type OptionSide = "BUY_TO_OPEN" | "SELL_TO_CLOSE";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

export function expiryWords(e: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(e);
  return m ? `${Number(m[3])} ${MONTHS[Number(m[2]) - 1]} ${m[1].slice(2)}` : e;
}

export function strikeWords(s: number): string {
  return Number.isInteger(s) ? String(s) : String(Number(s.toFixed(3)));
}

export function contractWords(r: OptionRow): string {
  return `${r.underlying} ${expiryWords(r.expiry)} ${strikeWords(r.strike)} ${r.right === "P" ? "PUT" : "CALL"}`;
}

export function dollars(v: number): string {
  return `${v < 0 ? "-" : ""}$${Math.abs(v).toLocaleString("en-US", { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

export function premiumWords(limit: number, contracts: number): string {
  return `${limit.toFixed(2)} x 100 x ${contracts} = ${dollars(limit * 100 * contracts)}`;
}

export function whereWords(mode: string | undefined): string {
  return mode === "live" ? "Interactive Brokers · LIVE (REAL MONEY) (your own book)" : mode === "paper" ? "Interactive Brokers · PAPER (your own book)" : "Interactive Brokers · your own book · mode not read";
}

export function headerWords(r: OptionRow, side: OptionSide, contracts: number, limit: number | null, mode: string | undefined): string {
  const s = side === "BUY_TO_OPEN" ? "BUY TO OPEN" : "SELL TO CLOSE";
  const l = limit !== null && limit > 0 ? `LIMIT ${limit.toFixed(2)}` : "LIMIT —";
  return `${s} ${contracts} ${contractWords(r)} · ${l} · day · ${whereWords(mode)}`;
}

export function sendLabel(mode: string | undefined): string {
  return `Send to Interactive Brokers · ${mode === "live" ? "LIVE" : "PAPER"}`;
}

export function headFrom(head: HTMLElement, d: any, own: (mode: string | undefined) => string): string | undefined {
  const mode: string | undefined = typeof d?.mode === "string" ? d.mode : undefined;
  if (typeof d?.words === "string" && d.words) head.textContent = d.words;
  else if (mode) head.textContent = own(mode);
  if (mode) head.classList.toggle("live", mode === "live");
  return mode;
}

export function rowOf(underlying: string, k: { symbol: string; strike: number; root?: string | null }): OptionRow | null {
  const m = /(\d{2})(\d{2})(\d{2})([CP])\d{8}$/.exec(k.symbol.replace(/\s+/g, ""));
  if (!m) return null;
  return { underlying: underlying.toUpperCase(), expiry: `20${m[1]}-${m[2]}-${m[3]}`, strike: k.strike, right: m[4] as "C" | "P", root: (k.root ?? underlying).toUpperCase() };
}

export function ibkrRow(underlying: string, k: { symbol: string; strike: number; root?: string | null; multiplier?: number | null; non_standard?: boolean | null }): OptionRow | null {
  if (underlying.startsWith("$") || k.non_standard === true) return null;
  if (k.multiplier != null && Number(k.multiplier) !== 100) return null;
  const r = rowOf(underlying, k);
  return r && r.root === r.underlying ? r : null;
}

export function ibkrTicketHref(r: OptionRow): string {
  const q = new URLSearchParams({ under: r.underlying, exp: r.expiry, strike: String(r.strike), right: r.right, root: r.root });
  return `/option-ticket?${q.toString()}`;
}

export function rowFromParams(q: URLSearchParams): OptionRow | null {
  const under = (q.get("under") ?? "").toUpperCase();
  const exp = q.get("exp") ?? "";
  const strike = Number(q.get("strike"));
  const right = q.get("right");
  if (!/^[A-Z.]{1,6}$/.test(under) || !/^\d{4}-\d{2}-\d{2}$/.test(exp) || !(strike > 0) || (right !== "C" && right !== "P")) return null;
  return { underlying: under, expiry: exp, strike, right, root: (q.get("root") ?? under).toUpperCase() };
}

export function previewBody(r: OptionRow, side: OptionSide, contracts: number, limit: number): Record<string, unknown> | string {
  if (!Number.isInteger(contracts) || contracts < 1) return "Contracts: a whole number, 1 or more.";
  if (!(limit > 0)) return "A limit price above 0.";
  if (Math.abs(limit * 100 - Math.round(limit * 100)) > 1e-6) return "The limit is in cents (a price step of 0.01).";
  return { underlying: r.underlying, expiry: r.expiry, strike: r.strike, right: r.right, root: r.root, side, contracts, limit };
}

export function sendBody(previewId: string, ticks: { tick?: boolean; margin_tick?: boolean; go_ahead?: boolean }, proof?: Record<string, unknown>): Record<string, unknown> {
  const b: Record<string, unknown> = { preview_id: previewId };
  if (ticks.tick) b.tick = true;
  if (ticks.margin_tick) b.margin_tick = true;
  if (ticks.go_ahead) b.go_ahead = true;
  return { ...b, ...(proof ?? {}) };
}

export function previewView(p: any): HTMLElement {
  const box = h("div", { class: "opt-preview" });
  box.append(h("p", { class: "opt-head" }, h("b", {}, p.words ?? "")));
  if (p.what) box.append(h("p", { class: "small" }, p.what));
  if (p.premium) box.append(h("p", {}, "Premium: ", num(p.premium.words, p.premium.src)));
  if (p.passed === false) {
    box.append(note(`Refused: ${p.detail ?? p.reason ?? "no reason given"}`, "bad"));
    if (p.book?.words) box.append(h("p", { class: "small" }, num(p.book.words, p.book.src)));
    return box;
  }
  const b = p.broker ?? {};
  box.append(
    h(
      "p",
      {},
      "IBKR commission: ",
      num(typeof b.commission === "number" ? dollars(b.commission) : "not given", b.src),
      " · margin change: ",
      num(typeof b.initial_margin_change === "number" ? dollars(b.initial_margin_change) : "not given", b.src),
    ),
  );
  if (p.book) {
    const cash = typeof p.book.cash === "number" ? dollars(p.book.cash) : "not read";
    const after = typeof p.cash_after === "number" ? dollars(p.cash_after) : "not worked out";
    box.append(h("p", {}, "Your book's cash: ", num(cash, p.book.src), " → after this order: ", num(after, p.book.src)));
    box.append(h("p", {}, num(p.book.words, p.book.src)));
  }
  if (p.lines?.words) box.append(h("p", {}, num(p.lines.words, p.lines.src ?? null)));
  for (const n of p.needs ?? []) box.append(note(n.plain ?? n.words, n.proof ? "bad" : "warn"));
  if (p.margin_words) box.append(note(p.margin_words, "warn"));
  for (const n of p.notices ?? []) box.append(note(n, "warn"));
  if (b.warning) box.append(note(`IBKR says: ${b.warning}`, "warn"));
  return box;
}

export function sendWordsOf(v: any): { text: string; kind: "good" | "warn" | "bad" } {
  if (v?.sent === true && v.unknown) return { text: v.said ?? "Sent, no clear answer from IBKR.", kind: "warn" };
  if (v?.sent === true) return { text: v.said ?? `Sent: ${v.order_ref}`, kind: "good" };
  if (v?.preview_again) return { text: `${v.detail ?? "Nothing sent."} Preview again.`, kind: "bad" };
  if (v?.need_tick || v?.need_margin_tick || v?.need_go_ahead || v?.need_proof) return { text: v.detail, kind: "warn" };
  return { text: v?.said ?? v?.detail ?? v?.error ?? "Nothing sent.", kind: "bad" };
}

let busy = false;

export function optionBusy(): boolean {
  return busy;
}

export async function optionTicketPage(
  root: HTMLElement,
  o: {
    sendOff?: (p: any) => string | null;
    sendCheck?: (p: any) => Promise<string | null>;
    bind?: (c: { stale: (why: string) => void }) => void;
    dress?: (contracts: HTMLInputElement) => void;
  } = {},
) {
  const r = rowFromParams(params());
  if (!r) {
    clear(root, note("Open the option ticket from a contract's card on the OPTIONS page (Ticket · IBKR).", "warn"));
    return;
  }
  setTitle(`${contractWords(r)} · IBKR ticket`);
  let mode: string | undefined;
  const m = await get("/api/live");
  mode = errorOf(m) ? undefined : m.data?.modes?.me?.mode;

  const sideSel = h("select", { name: "side", "aria-label": "Buy to open or sell to close" }, h("option", { value: "BUY_TO_OPEN" }, "BUY TO OPEN"), h("option", { value: "SELL_TO_CLOSE" }, "SELL TO CLOSE")) as HTMLSelectElement;
  const nIn = h("input", { name: "contracts", type: "number", min: "1", step: "1", value: "1", "aria-label": "Contracts (each is 100 shares)" }) as HTMLInputElement;
  const lIn = h("input", { name: "limit", type: "number", min: "0.01", step: "0.01", "aria-label": "Limit price per share, in dollars" }) as HTMLInputElement;
  const head = h("p", { class: `opt-head ${mode === "live" ? "live" : ""}` });
  const sum = h("p", { class: "opt-sum" });
  const out = h("div", { "aria-live": "polite" });
  const said = h("div", { "aria-live": "polite" });
  const previewBtn = h("button", { type: "submit" }, "Preview") as HTMLButtonElement;
  let shown: any = null;
  let epoch = 0;
  let asking = false;

  const side = () => sideSel.value as OptionSide;
  const ownHead = (md: string | undefined) => {
    const n = Number(nIn.value);
    const l = lIn.value === "" ? null : Number(lIn.value);
    return headerWords(r, side(), Number.isFinite(n) ? n : 0, l, md);
  };
  const paint = () => {
    const n = Number(nIn.value);
    const l = lIn.value === "" ? null : Number(lIn.value);
    head.textContent = ownHead(mode);
    const known = l !== null && l > 0 && Number.isInteger(n) && n > 0;
    sum.hidden = !known;
    sum.textContent = known ? `Premium: ${premiumWords(l, n)}` : "";
    if (shown || asking) {
      epoch++;
      shown = null;
      clear(out, note("The order changed: Preview again.", "warn"));
    }
  };
  for (const el of [sideSel, nIn, lIn]) el.addEventListener("input", paint);
  o.bind?.({
    stale: (why) => {
      epoch++;
      if (!shown && !asking) return;
      shown = null;
      clear(out, note(why, "warn"));
    },
  });

  const form = h(
    "form",
    { class: "opt-form" },
    h("label", {}, "Order ", sideSel),
    h("label", {}, "Contracts ", nIn),
    h("label", {}, "LIMIT ", lIn),
    h("span", { class: "dim" }, " day order"),
    " ",
    previewBtn,
  ) as HTMLFormElement;

  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (busy) return;
    const body = previewBody(r, side(), Number(nIn.value), Number(lIn.value));
    if (typeof body === "string") {
      clear(out, note(body, "bad"));
      return;
    }
    busy = true;
    asking = true;
    previewBtn.disabled = true;
    clear(out, note("Asking IBKR…"));
    const ep = epoch;
    const v = await post("/api/ticket/option/preview", body);
    busy = false;
    asking = false;
    previewBtn.disabled = false;
    if (ep !== epoch) return;
    if (errorOf(v)) {
      clear(out, note(errorOf(v)!, "bad"));
      return;
    }
    shown = v.data;
    mode = headFrom(head, v.data, ownHead) ?? mode;
    clear(out, previewView(v.data));
    if (v.data?.passed) out.append(sendPart(v.data));
  });

  function sendPart(p: any): HTMLElement {
    const wrap = h("div", { class: "opt-send" });
    const tick = p.need_tick ? (h("input", { type: "checkbox", "aria-label": "Tick to go on over what the Preview said" }) as HTMLInputElement) : null;
    const mtick = p.need_margin_tick ? (h("input", { type: "checkbox", "aria-label": "Tick to go on with the margin change" }) as HTMLInputElement) : null;
    const go = p.excluded ? (h("input", { type: "checkbox", "aria-label": "Go ahead with an excluded underlying, once" }) as HTMLInputElement) : null;
    const pw = p.need_proof ? (h("input", { type: "password", autocomplete: "current-password", "aria-label": "Your screen password" }) as HTMLInputElement) : null;
    const btn = h("button", { type: "button", class: p.mode === "live" ? "real" : "" }, sendLabel(p.mode)) as HTMLButtonElement;
    if (tick) wrap.append(h("label", {}, tick, " Tick to go on"));
    if (mtick) wrap.append(h("label", {}, mtick, " Tick to go on with the margin change"));
    if (go) wrap.append(h("label", {}, go, ` Go ahead: ${p.excluded} (once)`));
    const off = o.sendOff?.(p) ?? null;
    if (off) btn.disabled = true;
    const send = async (proof?: Record<string, unknown>) => {
      if (busy) return;
      busy = true;
      btn.disabled = true;
      const offNow = shown !== p ? "The Preview is gone: preview again." : ((o.sendCheck ? await o.sendCheck(p) : o.sendOff?.(p)) ?? null);
      if (offNow || shown !== p) {
        busy = false;
        clear(said, note(offNow ?? "The Preview is gone: preview again.", "bad"));
        return;
      }
      clear(said, note("Sending…"));
      const v = await post("/api/ticket/option/send", sendBody(p.preview_id, { tick: tick?.checked, margin_tick: mtick?.checked, go_ahead: go?.checked }, proof));
      busy = false;
      btn.disabled = shown !== p || !!o.sendOff?.(p);
      if (errorOf(v)) {
        clear(said, note(`Not sent: ${errorOf(v)}`, "bad"));
        return;
      }
      mode = headFrom(head, v.data, ownHead) ?? mode;
      const w = sendWordsOf(v.data);
      clear(said, note(w.text, w.kind));
      if (v.data?.sent || v.data?.preview_again) {
        shown = null;
        clear(out);
        void orders();
      }
    };
    btn.addEventListener("click", () => send(pw && pw.value ? { password: pw.value } : undefined));
    if (pw) wrap.append(h("label", {}, "Password ", pw), tapButtons(p.proof_action, (proof) => send(proof as any), said));
    wrap.append(" ", btn);
    if (off) wrap.append(note(off, "warn"));
    return wrap;
  }

  const list = h("div", {});
  const cells = new CancelCells(() => void orders());
  async function orders() {
    const v = await get("/api/options/book");
    if (errorOf(v)) {
      clear(list, note(`Your option orders could not be read: ${errorOf(v)}`, "warn"));
      return;
    }
    const working: any[] = (v.data?.orders ?? []).filter((o: any) => o.working);
    if (!working.length) {
      clear(list, h("p", { class: "dim" }, "No option order of your book is working."));
      return;
    }
    clear(list, ...working.map((o: any) => orderLine(o, cells, v.data?.mode)));
    cells.done();
  }

  paint();
  o.dress?.(nIn);
  clear(
    root,
    panelHint(
      "Option ticket · IBKR",
      "IBKR me-book options (1 contract = 100 shares, day limit). Preview checks with IBKR without sending; Send places once.",
      head,
      form,
      sum,
      out,
      said,
      h("h3", {}, "Working option orders"),
      cells.told,
      list,
    ),
  );
  void orders();
}

export function optionCancelAsk(o: any, mode: string | undefined): CancelAsk {
  const live = mode === "live";
  return {
    key: `opt:${o.order_ref}`,
    question: `Cancel ${o.words}?`,
    yes: live ? "Yes, cancel (LIVE)" : "Yes, cancel",
    live,
    named: `CANCEL ${o.words}`,
    send: async () => {
      if (busy) return null;
      busy = true;
      try {
        const v = await post("/api/ticket/option/cancel", { order_ref: o.order_ref });
        return note(errorOf(v) ?? v.data?.said ?? "asked", v.data?.cancelled ? "good" : "bad");
      } finally {
        busy = false;
      }
    },
  };
}

export function orderLine(o: any, cells: CancelCells, mode: string | undefined): HTMLElement {
  return h("p", { class: "opt-order" }, cells.cell(optionCancelAsk(o, mode)), " ", h("span", { class: "tag" }, "OPT"), " ", num(o.words, o.src));
}
