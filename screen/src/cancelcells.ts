import { h, note, clear } from "./ui";
import { cancelQuestion, cancelStep, dayRuleWords, modeWords, stepBusy, workingOrderWords, type WorkingOrder } from "./ibkrticket";

export interface CancelAsk {
  key: string;
  question: string;
  title?: string;
  yes: string;
  live: boolean;
  named: string;
  send: () => Promise<HTMLElement | null>;
  prepare?: () => Promise<HTMLElement | null>;
}

interface Kept {
  el: HTMLElement;
  ask: CancelAsk;
  phase: "idle" | "ask" | "sending" | "told";
  answer?: HTMLElement;
}

export class CancelCells {
  readonly told = h("div", { class: "cx-told", "aria-live": "polite" });
  private kept = new Map<string, Kept>();
  private drawn = new Set<string>();
  private all: { el: HTMLElement; phase: "idle" | "ask" | "sending"; asks: CancelAsk[]; what: string; lines: HTMLElement } | null = null;
  private batch = false;
  /** after: called once an answer is in. lost: an answer that came once its panel was gone, said elsewhere with its own question's words. */
  constructor(
    private after?: () => void,
    private lost?: (question: string, answer: HTMLElement) => void,
  ) {}

  cell(a: CancelAsk): HTMLElement {
    let k = this.kept.get(a.key);
    if (!k) {
      k = { el: h("span", { class: "cx" }), ask: a, phase: "idle" };
      this.kept.set(a.key, k);
      this.paint(k);
    } else if (k.phase === "idle" || k.phase === "ask") {
      const changed = k.ask.question !== a.question || k.ask.yes !== a.yes;
      k.ask = a;
      if (changed) this.paint(k);
    }
    this.drawn.add(a.key);
    return k.el;
  }

  said(key: string): HTMLElement | null {
    const k = this.kept.get(key);
    if (!k || (k.phase !== "told" && k.phase !== "sending")) return null;
    this.drawn.add(key);
    return k.el;
  }

  open(key: string): HTMLElement | null {
    const k = this.kept.get(key);
    if (!k) return null;
    void this.begin(k);
    return k.el;
  }

  private async begin(k: Kept) {
    if (k.phase !== "idle" || this.batch) return;
    if (!k.ask.prepare) {
      k.phase = "ask";
      this.paint(k);
      // Never on Yes: a held Enter that opened the question would repeat on it.
      (k.el.querySelector(".cx-no") as HTMLButtonElement | null)?.focus?.();
      return;
    }
    k.phase = "sending";
    this.paint(k);
    const refused = await k.ask.prepare();
    if (refused) {
      k.answer = h("span", { class: "cx-said" }, h("strong", {}, `${k.ask.named} · `), refused);
      k.phase = "told";
    } else k.phase = "ask";
    this.paint(k);
  }

  allActive(): boolean {
    return this.all !== null && this.all.phase !== "idle";
  }

  asking(): boolean {
    return [...this.kept.values()].some((k) => k.phase !== "idle") || (this.all !== null && this.all.phase !== "idle");
  }

  done() {
    for (const [key, k] of this.kept) {
      if (this.drawn.has(key) || k.phase === "sending") continue;
      if (k.phase === "told" && k.answer) this.keepTold(k.answer, key);
      this.kept.delete(key);
    }
    this.drawn.clear();
  }

  allCell(asks: CancelAsk[], button: string, what: string): HTMLElement {
    if (!this.all) this.all = { el: h("div", { class: "cx-all" }), phase: "idle", asks, what, lines: h("div", { class: "cx-lines", "aria-live": "polite" }) };
    const a = this.all;
    if (a.phase !== "sending") {
      const changed = a.asks.map((x) => x.key).join() !== asks.map((x) => x.key).join() || a.what !== what;
      a.asks = asks;
      a.what = what;
      if (changed && a.phase === "ask") a.phase = "idle";
    }
    this.paintAll(button);
    return a.el;
  }

  settled(key: string) {
    const k = this.kept.get(key);
    if (k && (k.phase === "told" || k.phase === "idle")) this.kept.delete(key);
    for (const line of [...this.told.children]) if ((line as HTMLElement).dataset.key === key) line.remove();
  }

  private keepTold(answer: HTMLElement, key?: string) {
    const line = h("div", { class: "ob-told", "data-key": key ?? null }, answer);
    line.append(h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss this line", onclick: () => line.remove() }, "×"));
    this.told.prepend(line);
  }

  private paint(k: Kept) {
    const a = k.ask;
    k.el.className = `cx${a.live ? " live" : ""}${k.phase === "idle" ? "" : ` ${k.phase}`}`;
    if (k.phase === "idle") {
      const btn = h("button", { type: "button", class: `mini cx-btn${a.live ? " live" : ""}`, "aria-label": `Cancel: ${a.named}` }, "Cancel") as HTMLButtonElement;
      btn.addEventListener("click", () => void this.begin(k));
      return clear(k.el, btn);
    }
    if (k.phase === "told") {
      const x = h("button", { type: "button", class: "quiet mini", "aria-label": "Dismiss this line" }, "×");
      x.addEventListener("click", () => {
        k.phase = "idle";
        k.answer = undefined;
        this.paint(k);
      });
      return clear(k.el, k.answer ?? "", x);
    }
    const yes = h("button", { type: "button", class: `mini primary cx-yes${a.live ? " live" : ""}` }, a.yes) as HTMLButtonElement;
    const no = h("button", { type: "button", class: "mini cx-no" }, "No") as HTMLButtonElement;
    yes.disabled = no.disabled = k.phase === "sending";
    guardYes(yes, () => void this.run(k));
    no.addEventListener("click", () => {
      if (k.phase !== "ask") return;
      k.phase = "idle";
      this.paint(k);
    });
    const rule = a.title ? [h("span", { class: "cx-rule" }, a.title), " "] : [];
    clear(k.el, h("strong", { class: "cx-q" }, a.question), " ", ...rule, yes, " ", no);
  }

  private async run(k: Kept): Promise<HTMLElement | null> {
    if (k.phase !== "ask") return null;
    k.phase = "sending";
    this.paint(k);
    const ans = await k.ask.send();
    if (ans === null) {
      k.phase = "ask";
      this.paint(k);
      return null;
    }
    if (this.lost && !this.told.isConnected) this.lost(k.ask.question, ans.cloneNode(true) as HTMLElement);
    k.answer = h("span", { class: "cx-said" }, h("strong", {}, `${k.ask.named} · `), ans);
    k.phase = "told";
    this.paint(k);
    if (!k.el.isConnected && !this.batch) {
      this.keepTold(k.answer, k.ask.key);
      this.kept.delete(k.ask.key);
    }
    if (!this.batch) this.after?.();
    return k.answer;
  }

  private paintAll(button: string) {
    const a = this.all!;
    const live = a.asks.some((x) => x.live);
    const where = live ? (a.asks.every((x) => x.live) ? "LIVE (REAL MONEY)" : "PAPER and LIVE (REAL MONEY)") : "PAPER";
    a.el.className = `cx-all${live ? " live" : ""}`;
    if (a.phase === "idle") {
      const btn = h("button", { type: "button", class: `mini cx-btn${live ? " live" : ""}` }, button) as HTMLButtonElement;
      btn.addEventListener("click", () => {
        if (this.batch) return;
        a.phase = "ask";
        this.paintAll(button);
      });
      return clear(a.el, btn, a.lines);
    }
    const yes = h("button", { type: "button", class: `mini primary cx-yes${live ? " live" : ""}` }, live ? "Yes, cancel all (LIVE)" : "Yes, cancel all") as HTMLButtonElement;
    const no = h("button", { type: "button", class: "mini cx-no" }, "No") as HTMLButtonElement;
    yes.disabled = no.disabled = a.phase === "sending";
    no.addEventListener("click", () => {
      a.phase = "idle";
      this.paintAll(button);
    });
    guardYes(yes, async () => {
      if (a.phase !== "ask") return;
      a.phase = "sending";
      this.batch = true;
      this.paintAll(button);
      clear(a.lines);
      const asks = [...a.asks];
      for (const [i, x] of asks.entries()) {
        let k = this.kept.get(x.key);
        if (!k) {
          k = { el: h("span", { class: "cx" }), ask: x, phase: "idle" };
          this.kept.set(x.key, k);
        }
        if (k.phase === "sending") {
          a.lines.append(h("div", { class: "ob-told" }, `${i + 1} of ${asks.length}: `, h("strong", {}, `${x.named} · `), note("already being cancelled; its own answer is said on its row.", "info")));
          continue;
        }
        k.ask = x;
        k.phase = "ask";
        const ans = await this.run(k);
        const line = h("div", { class: "ob-told" }, `${i + 1} of ${asks.length}: `, ans ?? h("span", {}, h("strong", {}, `${x.named} · `), note("Not sent: another order step was on its way.", "warn")));
        a.lines.append(line);
        k.phase = "idle";
        k.answer = undefined;
        this.paint(k);
      }
      this.batch = false;
      a.phase = "idle";
      this.paintAll(button);
      this.after?.();
    });
    clear(a.el, h("strong", { class: "cx-q" }, `Cancel all ${a.asks.length} ${a.what} · ${where}?`), " ", yes, " ", no, a.lines);
  }
}

// Ignore key repeat and double-click so opening the confirm cannot immediately trigger Yes.
function guardYes(yes: HTMLButtonElement, go: () => void) {
  yes.addEventListener("keydown", (e) => {
    if (e.repeat) e.preventDefault();
  });
  yes.addEventListener("click", (e) => {
    if (e.detail > 1) return;
    go();
  });
}

export function ownCancelAsk(o: WorkingOrder, mode: "paper" | "live"): CancelAsk {
  return {
    key: `${mode}:${o.order_ref}`,
    question: cancelQuestion(o, mode),
    title: dayRuleWords(o),
    yes: mode === "live" ? "Yes, cancel (LIVE)" : "Yes, cancel",
    live: mode === "live",
    named: `CANCEL ${workingOrderWords(o)} · ${modeWords(mode)}`,
    send: () => {
      if (stepBusy()) return Promise.resolve(null);
      return new Promise((done) => {
        const el = cancelStep(o, mode, { tell: (_named, answer) => done(answer) });
        (el.querySelector("button.primary") as HTMLButtonElement).click();
      });
    },
  };
}

export function asWorkingOrder(o: any): WorkingOrder {
  return { order_ref: o.order_ref, side: String(o.side), symbol: o.symbol, shares: Number(o.shares), order_type: String(o.order_type ?? ""), limit_price: o.limit_price, status: o.status };
}

