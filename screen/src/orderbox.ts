import { get, errorOf } from "./api";
import { money } from "./fmt";
import { h, note, clear, hint } from "./ui";
import {
  CHANGED,
  changeStep,
  destWords,
  ibkrStatusWords,
  markWords,
  orderWords,
  TAKE_HELP,
  sendWords,
  stepBusy,
  takeStep,
  ticketControl,
  ticketForm,
  type ChangeStep,
  type Ticket,
  type TicketControl,
  type WorkingOrder,
} from "./ibkrticket";
import { CancelCells, ownCancelAsk } from "./cancelcells";
import type { ChartView, DragCut, PriceMark } from "./chart";
import { lateBoxWords } from "./chart";
import { optionRows, readOptions } from "./optionrows";

export const BOX_POLL_MS = 10_000;
const OVERTAKEN = "overtaken";

/** What is said of a drag that was cut. Esc is the user's own: the line going back is the answer. */
const CUT_WORDS: Record<DragCut, string | null> = {
  esc: null,
  lost: "The drag was interrupted: the line is back where it was; nothing was filled in.",
  gone: "The line left the chart during the drag: nothing was filled in.",
  redraw: "The chart was redrawn during the drag: the line is back where it was; nothing was filled in.",
};

export const BOX_WORDS = "Preview first. Nothing is sent from a click or a drag.";

export function chartPrice(p: number): number {
  return Math.round(p * 100) / 100;
}

export const POSITION_WORDS = "cost as booked; the chart's bars may be adjusted for splits; gain at Schwab's quote whenever Schwab has one for the symbol (on IBKR's bars too), else at the chart's last bar, the line saying which";

const whole = (n: number) => (Number.isInteger(n) ? String(n) : n.toFixed(4));

export function meBook(d: any, mode: string | undefined): any | null {
  if (!mode) return null;
  return (d?.books ?? []).find((b: any) => b.strategy === "me" && b.mode === mode) ?? null;
}

export function bookMarks(book: any, symbol: string, chartLast: { price: number; src: string; symbol: string; words?: string } | null): PriceMark[] {
  if (!book) return [];
  const last = chartLast?.symbol === symbol ? chartLast : null;
  const out: PriceMark[] = [];
  const p = (book.positions ?? []).find((x: any) => x.symbol === symbol && typeof x.shares === "number" && Math.abs(x.shares) > 1e-9);
  if (p && typeof p.avg_price === "number") {
    const at = last?.price ?? (typeof p.last_close === "number" ? p.last_close : null);
    const gain = at === null ? null : (at - p.avg_price) * p.shares;
    const named = last ? last.words : "the book's last close";
    out.push({
      key: "position",
      kind: "position",
      price: p.avg_price,
      words: `POSITION · ${whole(p.shares)} shares at ${p.avg_price.toFixed(2)} · `,
      extra: gain === null || at === null ? { text: "no last price", cls: "dim" } : { text: `${gain >= 0 ? "+" : "−"}${money(Math.abs(gain))} at ${at.toFixed(2)}${named ? `, ${named}` : ""}`, cls: gain >= 0 ? "up" : "down" },
      src: `${p.src}; the gain at ${at === null ? "—" : at.toFixed(2)}: ${last ? last.src : (p.last_close_src ?? "")}. ${POSITION_WORDS}`,
    });
  }
  for (const o of book.working ?? []) {
    if (o.symbol !== symbol) continue;
    const px = typeof o.limit_price === "number" ? o.limit_price : typeof o.stop_price === "number" ? o.stop_price : null;
    if (px === null) continue;
    const mine = o.status === "working" && typeof o.order_ref === "string";
    const differs = markWords(o);
    out.push({
      key: `working-${o.id}`,
      kind: differs ? "differs" : "working",
      price: px,
      words: `WORKING · ${workingWords(o)}${differs ? ` · ${differs}` : ""}`,
      src: differs ? `${o.src}; ${o.price_differs.src}` : o.src,
      cancel: mine,
      drag: mine && o.order_type === "LMT" && !differs,
    });
  }
  return out;
}

export function changeMark(p: number): PriceMark {
  return { key: "change", kind: "change", price: p, words: `change to ${p.toFixed(2)} · not sent` };
}

function asWorking(o: any): WorkingOrder {
  return { order_ref: o.order_ref, side: String(o.side), symbol: o.symbol, shares: Number(o.shares), order_type: String(o.order_type), limit_price: o.limit_price, status: o.status };
}

const ENDED = ["rejected", "cancelled", "filled", "gone"];

export function endedRow(d: any, mode: string | undefined, t: Ticket, ref?: string): any | null {
  if (!mode || d?.mode !== mode || typeof t.limit_price !== "number") return null;
  const row = (d?.orders ?? []).find(
    (o: any) =>
      o.book === "me" &&
      (o.mode === undefined || o.mode === mode) &&
      (ref === undefined || o.order_ref === undefined || o.order_ref === ref) &&
      o.symbol === t.symbol &&
      String(o.side).toUpperCase() === t.side &&
      Number(o.shares) === t.shares &&
      typeof o.limit_price === "number" &&
      Math.abs(o.limit_price - t.limit_price!) < 0.005,
  );
  return row && ENDED.includes(String(row.state)) ? row : null;
}

const KIND: Record<string, string> ={ LMT: "LIMIT", STP: "STOP", MOO: "AT OPEN", MKT: "MARKET" };

export function workingWords(o: any): string {
  const px = typeof o.limit_price === "number" ? ` ${o.limit_price.toFixed(2)}` : typeof o.stop_price === "number" ? ` ${o.stop_price.toFixed(2)}` : "";
  return `${String(o.side).toUpperCase()} ${whole(Number(o.shares))} ${KIND[o.order_type] ?? String(o.order_type)}${px} · ${String(o.status).toUpperCase()}`;
}

export interface OrderBox {
  el: HTMLElement;
  at: HTMLElement;
  open(side: "BUY" | "SELL"): void;
  close(): void;
  isOpen(): boolean;
  setSymbol(sym: string): void;
  setDesk(d: any): void;
  refresh(): void;
  stop(): void;
  control: TicketControl;
}

function toldLine(t: Ticket, answer: HTMLElement, here: boolean): HTMLElement {
  const go = answer.querySelector(".go-ahead");
  if (go && !here) go.replaceWith(h("span", { class: "warn" }, "Not offered here: the box no longer shows this order. Preview it again."));
  const line = h("div", { class: "ob-told" }, h("strong", {}, `${orderWords(t)} · `), answer);
  if (!here) line.append(h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss this line", onclick: () => line.remove() }, "×"));
  return line;
}

let boxes = 0;

export function orderBox(o: { view: ChartView; symbol: string; ownPoll: boolean; told: HTMLElement; kept?: HTMLElement }): OrderBox {
  const owner = String(++boxes);
  const view = o.view;
  let symbol = o.symbol;
  let shown = false;
  let meMode: string | undefined;
  let modeRead: Promise<void> = Promise.resolve();
  let desk: any = null;
  let lines = true;
  let picking = false;
  let reading = false;
  let modeSeq = 0;
  let listening = false;
  let timer: ReturnType<typeof setInterval> | null = null;
  let justSent = false;
  let sent: { mark: PriceMark; t: Ticket; ref: string; held: number | null; reads: number } | null = null;

  const out = h("div", { class: "ob-out", "aria-live": "polite" });
  const { form, sendBtn, limitRow, typeSel, sizer } = ticketForm({ symbol, side: "BUY", shares: "", fixed: true, cls: "ticket ob-form" });
  const sendRow = h("div", { class: "actions ob-send" }, sendBtn);
  const previewBtn = form.querySelector('button[type="submit"]') as HTMLButtonElement;
  const limitInput = form.elements.namedItem("limit_price") as HTMLInputElement;
  const symbolInput = form.elements.namedItem("symbol") as HTMLInputElement;
  const dest = h("div", { class: "ob-dest", role: "status" });
  const at = h("div", { class: "ob-at", hidden: true }, "Order at: ", h("strong", {}));
  const pickBtn = h("button", { type: "button", class: "mini ob-pick", "aria-pressed": "false", title: "A click or a tap on the chart sets the limit price; nothing is sent" }, "FROM CHART") as HTMLButtonElement;
  const linesBtn = h("button", { type: "button", class: "mini", "aria-pressed": "true", title: "Show or hide the order, position and working-order lines" }, "LINES") as HTMLButtonElement;
  const closeBtn = h("button", { type: "button", class: "quiet mini", "aria-label": "Close the order box" }, "×");
  const pickRow = h("div", { class: "ob-pickrow" }, pickBtn, h("span", { class: "dim small ob-pickstate" }));
  const workingEl = h("div", { class: "ob-working small" });
  const cells = new CancelCells(() => {
    paintSend();
    if (o.ownPoll) void readDesk();
  });
  const stepEl = h("div", { class: "ob-step" });
  let step: { kind: "change" | "take"; ref: string; mode: string; change?: ChangeStep } | null = null;
  let changeTo: number | null = null;
  limitRow.after(pickRow);
  const lateEl = h("p", { class: "ob-late small", role: "status", hidden: true });
  limitRow.before(lateEl);
  view.onLate((l) => {
    lateEl.hidden = l === null;
    lateEl.textContent = l === null ? "" : lateBoxWords(l);
  });
  form.querySelector(".actions")?.after(h("p", { class: "dim small ob-words" }, BOX_WORDS));
  typeSel.value = "limit";
  limitRow.hidden = false;

  form.addEventListener("submit", () => (modeRead = readMode()));
  const control = ticketControl({
    form,
    sendBtn,
    out,
    gate: async (p) => {
      if (!control.busy()) await modeRead;
      const now = control.busy() ? await readMode() : meMode;
      if (now === OVERTAKEN) return "The mode changed while it was read: preview again.";
      if (!now) return "The mode was not read: no Send from this box. Preview again, or use the ticket page.";
      if (p.mode !== now) return `This box read ${modeName(now)} but the Preview ran in ${modeName(p.mode)}: preview again.`;
      return null;
    },
    onStale: () => {
      if (previewShown()) clear(out, note(CHANGED, "warn"));
      justSent = false;
      paintSend();
      paintOrderLine();
    },
    afterSent: async (s, t) => {
      if (!s.sent) return;
      justSent = true;
      if (t.order_type === "limit" && typeof t.limit_price === "number" && typeof s.order_ref === "string")
        sent = {
          mark: { key: "sent", kind: "sent", price: t.limit_price, words: `${t.side} ${t.shares} LIMIT ${t.limit_price.toFixed(2)} · sent: waiting for the broker's read-back` },
          t,
          ref: s.order_ref,
          held: meBook(desk, meMode) ? heldNow(t.symbol) : null,
          reads: 0,
        };
      paintOrderLine();
    },
    alertsFirst: true,
    onIdle: () => {
      paintSend();
      paintOrderLine();
    },
    onPreview: () => {
      sendRow.scrollIntoView?.({ block: "nearest" });
      out.scrollIntoView?.({ block: "nearest" });
    },
    tell: (t, answer, replace) => {
      if (!replace || !(shown && out.isConnected && symbol === t.symbol)) return say(t, answer);
      const line = toldLine(t, answer, true);
      clear(out, line);
      line.scrollIntoView?.({ block: "nearest" });
    },
  });
  typeSel.addEventListener("change", () => {
    limitRow.hidden = typeSel.value !== "limit";
    if (typeSel.value !== "limit") setPicking(false);
    paintPick();
  });

  const optEl = h("div", { class: "ob-options small" });
  let optSeq = 0;
  const optCells = new CancelCells(() => void paintOptionWords());
  async function paintOptionWords() {
    const mine = ++optSeq;
    const d = await readOptions();
    if (mine !== optSeq) return;
    const chain = h("a", { class: "button mini", "data-nav": "1", href: `/options?symbol=${encodeURIComponent(symbol)}` }, "OPTIONS");
    if (typeof d === "string") return clear(optEl, note(`Options not read: ${d}`, "warn"), chain);
    const rows = optionRows(d, { under: symbol, cells: optCells });
    clear(optEl, optCells.told, ...rows, chain);
  }

  const el = h(
    "aside",
    { class: "obox", hidden: true, "aria-label": "Order box: Interactive Brokers, your book" },
    h("div", { class: "ob-head" }, dest, linesBtn, hint(BOX_HELP, "the order box"), closeBtn),
    form,
    workingEl,
    cells.told,
    optEl,
    stepEl,
    out,
    sendRow,
  );

  function grow(on: boolean) {
    el.closest(".wpanel")?.classList.toggle("ob-open", on);
    const app = document.getElementById("app");
    if (!app) return;
    if (on) {
      app.dataset.obBox = owner;
      app.classList.add("ob-open");
    } else if (app.dataset.obBox === owner) {
      delete app.dataset.obBox;
      app.classList.remove("ob-open");
    }
  }

  function told(): HTMLElement {
    return !o.told.isConnected && o.kept ? o.kept : o.told;
  }
  function say(t: Ticket, answer: HTMLElement) {
    const here = shown && out.isConnected && symbol === t.symbol;
    const line = toldLine(t, answer, here);
    (here ? out : told()).prepend(line);
    line.scrollIntoView?.({ block: "nearest" });
  }

  function previewShown(): boolean {
    return out.querySelector(".panel") !== null;
  }

  function modeName(m: string | undefined) {
    return m === "live" ? "LIVE" : m === "paper" ? "PAPER" : "no mode";
  }

  async function readMode(fresh = false) {
    const mine = ++modeSeq;
    const was = meMode;
    if (fresh || meMode === undefined) {
      meMode = undefined;
      reading = true;
      paintDest();
      paintSend();
    }
    const r = await get("/api/live");
    const m = errorOf(r) ? undefined : r.data?.modes?.me?.mode;
    const got = m === "live" || m === "paper" ? m : undefined;
    if (mine !== modeSeq) return OVERTAKEN;
    meMode = got;
    reading = false;
    if (step && step.mode !== meMode && !stepBusy()) closeStep();
    paintDest();
    if (was !== meMode && control.fresh()) {
      control.stale();
      clear(out, note(`The mode is now ${modeName(meMode)}: preview again.`, "warn"));
    }
    paintSend();
    paintBookLines();
    return got;
  }

  function paintDest() {
    const words = reading ? "Interactive Brokers · your book · reading the mode…" : destWords(meMode);
    const cls = meMode === "live" ? "live" : meMode === "paper" ? "paper" : reading ? "reading" : "unread";
    clear(dest, words);
    dest.className = `ob-dest ${cls}`;
    const strong = at.querySelector("strong") as HTMLElement;
    strong.textContent = words;
    strong.className = cls;
    el.classList.toggle("ob-live", meMode === "live");
  }

  function paintSend() {
    previewBtn.disabled = reading || control.busy();
    if (control.fresh()) {
      sendBtn.disabled = reading || !meMode;
      return;
    }
    sendBtn.disabled = true;
    sendBtn.textContent = meMode ? sendWords(meMode) : "Send";
    sendBtn.classList.toggle("live", meMode === "live");
    sendBtn.hidden = !meMode;
  }

  function limitNow(): number | null {
    const v = Number(limitInput.value);
    return typeSel.value === "limit" && limitInput.value !== "" && v > 0 ? v : null;
  }

  function sideNow(): string {
    return (form.querySelector('input[name="side"]:checked') as HTMLInputElement | null)?.value ?? "BUY";
  }

  let orderMark: PriceMark | null = null;
  let bookLines: PriceMark[] = [];
  function paintOrderLine() {
    const px = limitNow();
    const n = (form.elements.namedItem("shares") as HTMLInputElement).value || "?";
    orderMark = shown && px !== null && !justSent ? { key: "order", kind: "order", price: px, drag: true, words: `${sideNow()} ${n} LIMIT ${px.toFixed(2)} · not sent` } : null;
    paintMarks();
  }
  function heldNow(sym: string): number {
    const p = (meBook(desk, meMode)?.positions ?? []).find((x: any) => x.symbol === sym);
    return typeof p?.shares === "number" ? p.shares : 0;
  }
  function booksRead() {
    const book = meBook(desk, meMode);
    if (!sent || !book) return;
    if ((book.working ?? []).some((w: any) => w.order_ref === sent!.ref)) return void (sent = null);
    const now = heldNow(sent.t.symbol);
    if (sent.held !== null && now !== sent.held) return void (sent = null);
    sent.held ??= now;
    const ended = endedRow(desk, meMode, sent.t, sent.ref);
    if (ended) {
      say(sent.t, note(`The books read it back as ${String(ended.state).toUpperCase()}: look at Orders.`, "warn"));
      return void (sent = null);
    }
    if (++sent.reads >= 2) {
      say(sent.t, note("Not in the books' last two reads: look at Orders.", "warn"));
      sent = null;
    }
  }
  function paintGain() {
    if (!shown) return;
    bookLines = bookMarks(meBook(desk, meMode), symbol, view.lastPrice());
    paintMarks();
  }
  function paintBookLines() {
    const book = shown ? meBook(desk, meMode) : null;
    bookLines = bookMarks(book, symbol, view.lastPrice());
    const working = (book?.working ?? []).filter((w: any) => w.symbol === symbol);
    const modeKnown = meMode === "paper" || meMode === "live";
    const rowOf = (w: any) => {
      const mine = w.status === "working" && typeof w.order_ref === "string" && modeKnown;
      const differs = markWords(w);
      return h(
        "div",
        { class: "ob-w-row" },
        mine ? cells.cell(ownCancelAsk(asWorking(w), meMode as "paper" | "live")) : null,
        h("span", { class: "ob-w" }, `WORKING · ${workingWords(w)}`),
        ibkrStatusWords(w) ? h("span", { class: "ibkr-status dim", title: w.ibkr_status.src }, ibkrStatusWords(w)) : null,
        differs ? h("span", { class: "ob-differs", title: w.price_differs.src }, differs) : null,
        mine && w.order_type === "LMT" && !differs ? h("button", { type: "button", class: "mini", onclick: () => openChange(w) }, "Change price") : null,
        mine && w.order_type === "LMT" && differs ? h("button", { type: "button", class: "mini", onclick: () => openTake(w) }, "Take IBKR's price") : null,
      );
    };
    clear(workingEl, working.length ? working.map(rowOf) : null);
    cells.done();
    if (step && !stepBusy() && !working.some((w: any) => w.order_ref === step!.ref && w.status === "working")) {
      closeStep();
      if (book) stepEl.append(note("That order is no longer working here: nothing was asked of it.", "warn"));
    }
    paintMarks();
  }
  function paintMarks() {
    const sentMark = sent && sent.t.symbol === symbol ? [sent.mark] : [];
    const change = step?.kind === "change" && changeTo !== null ? [changeMark(changeTo)] : [];
    view.setMarks(shown && lines ? [...bookLines, ...change, ...sentMark, ...(orderMark ? [orderMark] : [])] : []);
  }

  function workingRow(ref: string): any | null {
    return (meBook(desk, meMode)?.working ?? []).find((w: any) => w.order_ref === ref && w.symbol === symbol) ?? null;
  }
  function tellStep(sym: string, named: string, answer: HTMLElement) {
    const here = shown && stepEl.isConnected && symbol === sym;
    const line = h("div", { class: "ob-told" }, h("strong", {}, `${named} · `), answer);
    if (!here) line.append(h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss this line", onclick: () => line.remove() }, "×"));
    (here ? out : told()).prepend(line);
    line.scrollIntoView?.({ block: "nearest" });
  }
  function closeStep() {
    step = null;
    changeTo = null;
    clear(stepEl);
    paintMarks();
  }
  function stepDone() {
    closeStep();
    paintSend();
    if (o.ownPoll) void readDesk();
  }
  function openCancel(w: any) {
    if (!meMode) return;
    cells.open(`${meMode}:${w.order_ref}`)?.scrollIntoView?.({ block: "nearest" });
  }
  function openTake(w: any) {
    if (stepBusy() || !meMode) return;
    const sym = w.symbol;
    step = { kind: "take", ref: w.order_ref, mode: meMode };
    changeTo = null;
    clear(stepEl, takeStep(asWorking(w), meMode, { tell: (n, a) => tellStep(sym, n, a), onIdle: stepDone, onClose: closeStep }));
    stepEl.scrollIntoView?.({ block: "nearest" });
    paintMarks();
  }
  function openChange(w: any): ChangeStep | null {
    if (stepBusy() || !meMode) return null;
    if (step?.kind === "change" && step.ref === w.order_ref && step.change) return step.change;
    const sym = w.symbol;
    changeTo = null;
    const c = changeStep(asWorking(w), meMode, {
      tell: (n, a) => tellStep(sym, n, a),
      onIdle: stepDone,
      onClose: closeStep,
      onTake: () => openTake(w),
      onPrice: (p) => {
        changeTo = p;
        paintMarks();
      },
    });
    step = { kind: "change", ref: w.order_ref, mode: meMode, change: c };
    clear(stepEl, c.el);
    stepEl.scrollIntoView?.({ block: "nearest" });
    paintMarks();
    return c;
  }
  function dragWorking(key: string, v: number) {
    const w = (meBook(desk, meMode)?.working ?? []).find((x: any) => `working-${x.id}` === key);
    if (!w || w.order_type !== "LMT" || w.status !== "working" || markWords(w)) return;
    const p = chartPrice(v);
    if (!(p > 0)) return;
    openChange(w)?.setPrice(p);
  }
  function xWorking(key: string) {
    const w = (meBook(desk, meMode)?.working ?? []).find((x: any) => `working-${x.id}` === key);
    if (w && workingRow(w.order_ref)) openCancel(w);
  }

  let dragFrom: { key: string; limit: string; change: { ref: string; price: string } | null } | null = null;
  const changeInput = () => stepEl.querySelector<HTMLInputElement>('input[name="new_price"]');
  function dragEdge(key: string, edge: "start" | "end" | "cut", why: DragCut = "redraw") {
    if (edge === "start") {
      dragFrom = { key, limit: limitInput.value, change: step?.kind === "change" ? { ref: step.ref, price: changeInput()?.value ?? "" } : null };
      return;
    }
    const from = dragFrom;
    dragFrom = null;
    if (edge === "end" || !from || from.key !== key) return;
    if (key === "order") {
      limitInput.value = from.limit;
      sizer.limitMoved();
      paintOrderLine();
    } else if (step?.kind === "change" && !stepBusy()) {
      const input = changeInput();
      if (from.change && from.change.ref === step.ref && input) {
        input.value = from.change.price;
        input.dispatchEvent(new Event("input"));
      } else closeStep();
    }
    const says = CUT_WORDS[why];
    if (says) out.prepend(h("p", { class: "note warn ob-cut" }, says));
  }

  function setPrice(v: number) {
    const p = chartPrice(v);
    if (!(p > 0) || control.busy()) return;
    limitInput.value = p.toFixed(2);
    control.stale();
    sizer.limitMoved();
  }

  function setPicking(on: boolean) {
    picking = on && typeSel.value === "limit";
    pickBtn.setAttribute("aria-pressed", String(picking));
    if (picking) {
      view.restDrawing();
      view.onPricePick(setPrice);
    } else view.onPricePick(null);
    paintPick();
  }
  function paintPick() {
    pickRow.hidden = typeSel.value !== "limit";
    const s = pickRow.querySelector(".ob-pickstate") as HTMLElement;
    s.textContent = picking ? "a click on the chart sets the price" : "off: clicks go to the chart";
  }
  pickBtn.addEventListener("click", () => setPicking(!picking));
  linesBtn.addEventListener("click", () => {
    lines = !lines;
    linesBtn.setAttribute("aria-pressed", String(lines));
    paintMarks();
  });
  closeBtn.addEventListener("click", () => close());
  form.addEventListener("input", () => paintOrderLine());

  async function readDesk() {
    const r = await get("/api/workspace");
    if (errorOf(r)) return;
    desk = r.data;
    booksRead();
    paintBookLines();
  }

  function open(side: "BUY" | "SELL") {
    if (control.busy()) {
      if (shown) return;
    } else {
      for (const r of form.querySelectorAll<HTMLInputElement>('input[name="side"]')) r.checked = r.value === side;
      sizer.refresh();
    }
    control.stale();
    if (shown) return;
    shown = true;
    el.hidden = false;
    at.hidden = false;
    grow(true);
    view.onMarkDrag((key, v) => (key === "order" ? setPrice(v) : key.startsWith("working-") ? dragWorking(key, v) : undefined));
    view.onMarkDragEdge(dragEdge);
    view.onPrice(paintGain);
    view.onMarkCancel((key) => key.startsWith("working-") && xWorking(key));
    view.onDrawingTool(() => setPicking(false));
    setPicking(typeSel.value === "limit");
    paintDest();
    paintSend();
    paintOrderLine();
    modeRead = readMode(true);
    document.addEventListener("visibilitychange", onShown);
    listening = true;
    const pageGone = () => {
      if (typeof document !== "undefined") return false;
      if (timer !== null) clearInterval(timer);
      timer = null;
      return true;
    };
    if (o.ownPoll) {
      void readDesk();
      timer = setInterval(() => {
        if (pageGone()) return;
        if (!el.isConnected) return stop();
        if (document.hidden) return;
        void readMode();
        void readDesk();
      }, BOX_POLL_MS);
    } else {
      timer = setInterval(() => {
        if (pageGone()) return;
        if (!el.isConnected) return stop();
        if (!document.hidden) void readMode();
      }, BOX_POLL_MS);
    }
    queueMicrotask(() => (form.elements.namedItem("shares") as HTMLInputElement).focus());
  }

  function onShown() {
    if (!shown || document.hidden) return;
    modeRead = readMode(true);
    if (o.ownPoll) void readDesk();
  }

  function stop() {
    if (timer !== null) clearInterval(timer);
    timer = null;
    if (listening && typeof document !== "undefined") document.removeEventListener("visibilitychange", onShown);
    listening = false;
    if (shown) grow(false);
  }

  function close() {
    stop();
    shown = false;
    el.hidden = true;
    at.hidden = true;
    grow(false);
    setPicking(false);
    view.onMarkDrag(null);
    view.onMarkDragEdge(null);
    view.onPrice(null);
    dragFrom = null;
    view.onMarkCancel(null);
    view.onDrawingTool(null);
    if (!stepBusy()) closeStep();
    control.stale();
    clear(out);
    paintMarks();
  }

  function setSymbol(sym: string) {
    if (sym === symbol) return;
    const cut = dragFrom !== null;
    dragFrom = null;
    view.endDrag();
    const had = previewShown();
    symbol = sym;
    symbolInput.value = sym;
    if (!stepBusy()) closeStep();
    limitInput.value = "";
    control.stale();
    sizer.limitMoved();
    if (shown && had) clear(out, note(`The chart now shows ${sym}: the limit price is cleared; preview again.`, "warn"));
    if (cut) out.prepend(h("p", { class: "note warn ob-cut" }, "The symbol changed during the drag: nothing was filled in."));
    paintOrderLine();
    paintBookLines();
    void paintOptionWords();
  }

  paintDest();
  paintPick();
  return {
    el,
    at,
    open,
    close,
    isOpen: () => shown,
    setSymbol,
    setDesk: (d) => {
      desk = d;
      booksRead();
      if (shown) void paintOptionWords();
      if (shown) paintBookLines();
    },
    refresh: () => {
      if (shown) paintBookLines();
    },
    stop,
    control,
  };
}

const BOX_HELP =
  "IBKR me-book ticket for the chart's symbol. Click chart (FROM CHART) or drag the amber line to set limit price — nothing sends until Preview and Send. Amber = draft, green = position, blue = working order. Cancel and Change ask before sending. " + TAKE_HELP;
