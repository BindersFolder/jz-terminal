import "./record.css";
import { alpacaStatus, chartView, getActiveChart, moomooStatus, schwabStatus, webullStatus, type ChartState, type ChartView } from "./chart";
import { SIGNED_OUT } from "./orderreq";
import { clear, h } from "./ui";
import { symbolParam } from "./windows";

/* One button for the recording behind a chart's "⋯", in view on every page. It records with a chart of its own that
 * nobody sees, so the recording goes on while the page, its chart or its stock changes. */

const LOAD_MS = 20_000;
/** How long the line that says it was saved stands. */
const SAID_MS = 60_000;

interface Rec {
  symbol: string;
  view: ChartView | null;
  since: number;
  /** Stopped before its chart had read its bars. */
  off: boolean;
}
let rec: Rec | null = null;
let saving: Promise<void> | null = null;
const buttons = new Set<{ el: HTMLButtonElement; word: HTMLElement; paint(): void }>();
let tell: (...kids: (Node | string)[]) => void = () => {};
/** Where the page says what came of it. */
export const tellRecording = (fn: typeof tell) => void (tell = fn);

/** The dots beside a stock's name; also those of a chart that is off the page for now. */
const dots = new Set<WeakRef<HTMLButtonElement>>();

const paintAll = () => {
  for (const r of [...dots]) {
    const b = r.deref();
    if (b) paintDot(b);
    else dots.delete(r);
  }
  for (const b of [...buttons]) b.el.isConnected || !b.el.dataset.shown ? b.paint() : buttons.delete(b);
};

/** The chart last used, while it is on the page: its stock and its bars. Else the stock last shown on Trade, by the minute. */
function shownNow(): { symbol: string; state?: Partial<ChartState> } | null {
  const c = getActiveChart();
  const s = c?.el.isConnected ? symbolParam(c.symbol?.() ?? "") : null;
  if (c && s) return { symbol: s, state: { ...c.state(), type: "candles", inds: [] } };
  let last: string | null = null;
  try {
    last = localStorage.getItem("ws.symbol");
  } catch {
  }
  const kept = symbolParam(last ?? "");
  return kept ? { symbol: kept } : null;
}

const host = () => h("div", { class: "rec-host", "aria-hidden": "true", inert: "" });

/** The stock on the chart, or `want`: by that chart's bars if it shows it. */
async function start(want?: string) {
  const shown = shownNow();
  const at = want && shown?.symbol !== want ? { symbol: want } : shown;
  if (!at) return tell("Pick a stock first");
  const mine: Rec = (rec = { symbol: at.symbol, view: null, since: Date.now(), off: false });
  paintAll();
  const box = host();
  const end = (words?: string) => {
    if (rec === mine) rec = null;
    mine.view?.dispose();
    box.remove();
    paintAll();
    if (words) tell(words);
  };
  try {
    const [schwab, webull, moomoo, alpaca] = await Promise.all([schwabStatus(), webullStatus(), moomooStatus(), alpacaStatus()]);
    if (mine.off) return end();
    const view = (mine.view = chartView({ schwab, webull, moomoo, alpaca, avoidIbkr: true, defaultSource: at.state?.source ?? null, state: at.state, unseen: true }));
    box.append(view.el);
    document.body.append(box);
    let late: ReturnType<typeof setTimeout> | undefined;
    await Promise.race([view.show(at.symbol), new Promise((ok) => (late = setTimeout(ok, LOAD_MS)))]);
    clearTimeout(late);
    if (mine.off) return end();
    const r = view.recorder!;
    r.hear((on, saved) => {
      if (on || !saved) return;
      // Its hour is over, or it was stopped: the button is free at once, the chart goes when it is saved.
      if (rec === mine) rec = null;
      paintAll();
      tell(`Saving ${mine.symbol}…`);
      const done = (saving = saved.catch(() => {}).then(() => {
        if (saving === done) saving = null;
        const words = [...r.said.childNodes];
        end();
        tell(...(words.length ? words : [`${mine.symbol} was not saved`]));
      }));
    });
    r.toggle();
    if (!r.on()) return end(r.said.textContent || `No bars of ${at.symbol} to record`);
    mine.since = Date.now();
    paintAll();
  } catch (e) {
    console.error(e);
    end(`${at.symbol} could not be recorded`);
  }
}

function stop() {
  const r = rec;
  if (!r) return;
  if (r.view?.recorder?.on()) return r.view.recorder.toggle();
  r.off = true;
  rec = null;
  paintAll();
}

/** Records this stock, or stops while it is the one recorded. Another one's recording ends and is saved first. */
export function recordStock(symbol: string): void {
  const s = symbolParam(symbol);
  if (!s) return;
  const on = rec?.symbol === s;
  stop();
  if (!on) void start(s);
}

function paintDot(b: HTMLButtonElement) {
  const s = b.dataset.record!;
  const on = rec !== null && rec.symbol === s;
  b.classList.toggle("is-on", on);
  b.setAttribute("aria-pressed", String(on));
  b.title = on ? `Recording ${s} since ${clockOf(rec!.since)}. Tap to stop and save.` : `Record ${s}`;
  b.setAttribute("aria-label", on ? `Stop recording ${s}` : `Record ${s}`);
}

/** The dot beside a stock's name: it records that stock, whatever else is on the page. */
export function recordDot(symbol: string): HTMLButtonElement {
  const b = h("button", { type: "button", class: "mini rec-b rec-bar rec-at" }, h("i", { class: "rec-dot", "aria-hidden": "true" })) as HTMLButtonElement;
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    recordStock(b.dataset.record!);
  });
  dots.add(new WeakRef(b));
  recordAbout(b, symbol);
  return b;
}

/** The dot follows the stock shown. */
export function recordAbout(b: HTMLButtonElement, symbol: string): void {
  b.dataset.record = symbolParam(symbol) ?? "";
  b.style.visibility = b.dataset.record ? "" : "hidden";
  paintDot(b);
}

/** Before the user logs out: what was recorded is saved first. Null while there is nothing to save. */
export const endRecording = (): Promise<void> | null => (stop(), saving);

export const recordingNow = (): string | null => rec?.symbol ?? null;

const clockOf = (at: number) => new Date(at).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });

/** "rail": in the left rail, over its name. "bar": in the head of a window of its own. `rest`: it shows only while it records. */
export function recordButton(place: "rail" | "bar", rest = false): HTMLButtonElement {
  const word = h("span", { class: "rec-word" });
  const el = h("button", { type: "button", class: place === "rail" ? "rail-a rec-b" : "mini rec-b rec-bar", onclick: () => (rec ? stop() : void start()) }, h("i", { class: "rec-dot", "aria-hidden": "true" }), word) as HTMLButtonElement;
  const paint = () => {
    if (el.isConnected) el.dataset.shown = "1";
    el.hidden = rest && !rec;
    el.classList.toggle("is-on", rec !== null);
    el.setAttribute("aria-pressed", String(rec !== null));
    word.textContent = rec ? rec.symbol : "Record";
    el.title = rec ? `Recording ${rec.symbol} since ${clockOf(rec.since)}. Tap to stop and save.` : `Record ${shownNow()?.symbol ?? "the stock on the chart"}`;
    el.setAttribute("aria-label", rec ? `Stop recording ${rec.symbol}` : "Record");
  };
  // Its words name the stock a tap would record now.
  el.addEventListener("pointerenter", paint);
  buttons.add({ el, word, paint });
  paint();
  return el;
}

/** For the line at the top: it stands a minute, unless something else was said there since. */
export function sayFor(line: HTMLElement) {
  let mine: ChildNode | null = null;
  let over: ReturnType<typeof setTimeout> | undefined;
  return (...kids: (Node | string)[]) => {
    clear(line, ...kids);
    const first = (mine = line.firstChild);
    clearTimeout(over);
    over = setTimeout(() => mine === first && line.firstChild === first && clear(line), SAID_MS);
  };
}

if (typeof window !== "undefined") {
  window.addEventListener(SIGNED_OUT, stop);
  window.addEventListener("station:logged-out", stop);
}
