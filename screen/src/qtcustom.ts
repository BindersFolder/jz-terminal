import { dayOf } from "./chartdata";
import { toEpochSec, type OhlcBar } from "./qtseries";
import { clear, h } from "./ui";

export interface CustomIndicatorDef {
  id: string;
  name: string;
  overlay: boolean;
  code: string;
  updatedAt: number;
}

export const CUSTOM_IND_STORAGE_KEY = "jz.qtcustom.v1";
export const CUSTOM_IND_EVENT = "jz:qtcustom";

export const CUSTOM_IND_TEMPLATE = `// Return an object of numeric/null arrays matching bars.length.
// Helpers in h: sma, ema, rsi, stdev, highest, lowest, atr, vwap.
const closes = bars.map((b) => b.close);
return {
  fast: h.ema(closes, 8),
  slow: h.ema(closes, 21),
};
`;

function sma(src: readonly number[], len: number): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(src.length).fill(null);
  let sum = 0;
  for (let i = 0; i < src.length; i++) {
    sum += src[i];
    if (i >= n) sum -= src[i - n];
    if (i >= n - 1) out[i] = sum / n;
  }
  return out;
}

function ema(src: readonly number[], len: number): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(src.length).fill(null);
  if (src.length < n) return out;
  let sum = 0;
  for (let i = 0; i < n; i++) sum += src[i];
  let prev = sum / n;
  out[n - 1] = prev;
  const k = 2 / (n + 1);
  for (let i = n; i < src.length; i++) {
    prev = src[i] * k + prev * (1 - k);
    out[i] = prev;
  }
  return out;
}

function rsi(src: readonly number[], len = 14): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(src.length).fill(null);
  if (src.length <= n) return out;
  let gain = 0;
  let loss = 0;
  for (let i = 1; i <= n; i++) {
    const ch = src[i] - src[i - 1];
    if (ch >= 0) gain += ch;
    else loss -= ch;
  }
  let avgG = gain / n;
  let avgL = loss / n;
  out[n] = avgL === 0 ? 100 : 100 - 100 / (1 + avgG / avgL);
  for (let i = n + 1; i < src.length; i++) {
    const ch = src[i] - src[i - 1];
    avgG = (avgG * (n - 1) + (ch > 0 ? ch : 0)) / n;
    avgL = (avgL * (n - 1) + (ch < 0 ? -ch : 0)) / n;
    out[i] = avgL === 0 ? 100 : 100 - 100 / (1 + avgG / avgL);
  }
  return out;
}

function stdev(src: readonly number[], len: number): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(src.length).fill(null);
  for (let i = n - 1; i < src.length; i++) {
    let mean = 0;
    for (let j = i - n + 1; j <= i; j++) mean += src[j];
    mean /= n;
    let sq = 0;
    for (let j = i - n + 1; j <= i; j++) {
      const d = src[j] - mean;
      sq += d * d;
    }
    out[i] = Math.sqrt(sq / n);
  }
  return out;
}

function highest(src: readonly number[], len: number): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(src.length).fill(null);
  for (let i = n - 1; i < src.length; i++) {
    let hi = -Infinity;
    for (let j = i - n + 1; j <= i; j++) if (src[j] > hi) hi = src[j];
    out[i] = hi;
  }
  return out;
}

function lowest(src: readonly number[], len: number): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(src.length).fill(null);
  for (let i = n - 1; i < src.length; i++) {
    let lo = Infinity;
    for (let j = i - n + 1; j <= i; j++) if (src[j] < lo) lo = src[j];
    out[i] = lo;
  }
  return out;
}

function atr(bars: readonly OhlcBar[], len = 14): (number | null)[] {
  const n = Math.max(1, Math.floor(len));
  const out: (number | null)[] = new Array(bars.length).fill(null);
  if (bars.length <= n) return out;
  const tr = bars.map((b, i) => {
    if (i === 0) return b.high - b.low;
    const pc = bars[i - 1].close;
    return Math.max(b.high - b.low, Math.abs(b.high - pc), Math.abs(b.low - pc));
  });
  let sum = 0;
  for (let i = 1; i <= n; i++) sum += tr[i];
  let prev = sum / n;
  out[n] = prev;
  for (let i = n + 1; i < bars.length; i++) {
    prev = (prev * (n - 1) + tr[i]) / n;
    out[i] = prev;
  }
  return out;
}

function vwap(bars: readonly OhlcBar[]): (number | null)[] {
  const out: (number | null)[] = new Array(bars.length).fill(null);
  let pv = 0;
  let vv = 0;
  for (let i = 0; i < bars.length; i++) {
    const b = bars[i];
    const tp = (b.high + b.low + b.close) / 3;
    const vol = b.volume ?? 0;
    pv += tp * vol;
    vv += vol;
    out[i] = vv > 0 ? pv / vv : tp;
  }
  return out;
}

/** VWAP that starts again at a bar, the first one of the day shown, and on each day read before it. */
export function vwapFrom(bars: readonly OhlcBar[], from: number): (number | null)[] {
  const day = (i: number) => dayOf(toEpochSec(bars[i].time));
  const starts = [0];
  for (let i = 1; i <= from && i < bars.length; i++) if (i === from || day(i) !== day(i - 1)) starts.push(i);
  return starts.flatMap((at, k) => vwap(bars.slice(at, starts[k + 1])));
}

export const QT_MATH_HELPERS = {
  sma,
  ema,
  rsi,
  stdev,
  highest,
  lowest,
  atr,
  vwap,
};

export function loadCustomIndicators(): CustomIndicatorDef[] {
  try {
    const raw = localStorage.getItem(CUSTOM_IND_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as CustomIndicatorDef[]) : [];
  } catch {
    return [];
  }
}

export function saveCustomIndicators(list: CustomIndicatorDef[]) {
  try {
    localStorage.setItem(CUSTOM_IND_STORAGE_KEY, JSON.stringify(list));
  } catch {
  }
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent(CUSTOM_IND_EVENT));
  }
}

export function upsertCustomIndicator(def: CustomIndicatorDef): CustomIndicatorDef[] {
  const all = loadCustomIndicators();
  const clean: CustomIndicatorDef = { ...def, name: def.name.trim() || "Custom indicator", updatedAt: Date.now() };
  const idx = all.findIndex((x) => x.id === clean.id);
  if (idx >= 0) all[idx] = clean;
  else all.unshift(clean);
  saveCustomIndicators(all);
  return all;
}

export function deleteCustomIndicator(id: string): CustomIndicatorDef[] {
  const next = loadCustomIndicators().filter((x) => x.id !== id);
  saveCustomIndicators(next);
  return next;
}

export function evaluateCustomIndicator(
  def: CustomIndicatorDef,
  bars: readonly OhlcBar[],
  dayFrom = 0,
): { outputs: Record<string, (number | null)[]>; error?: string } {
  if (!bars.length) return { outputs: {} };
  try {
    const fn = new Function("bars", "h", def.code) as (b: readonly OhlcBar[], h: typeof QT_MATH_HELPERS) => unknown;
    const res = fn(bars, dayFrom ? { ...QT_MATH_HELPERS, vwap: (b) => (b.length === bars.length ? vwapFrom(b, dayFrom) : vwap(b)) } : QT_MATH_HELPERS);
    if (!res || typeof res !== "object") {
      return { outputs: {}, error: "Indicator must return an object mapping line names to value arrays." };
    }
    const outputs: Record<string, (number | null)[]> = {};
    for (const [k, v] of Object.entries(res as Record<string, unknown>)) {
      if (!Array.isArray(v)) continue;
      outputs[k] = v.map((x) => (typeof x === "number" && Number.isFinite(x) ? x : null));
    }
    if (!Object.keys(outputs).length) {
      return { outputs: {}, error: "Returned object has no numeric arrays." };
    }
    return { outputs };
  } catch (err: any) {
    return { outputs: {}, error: String(err?.message ?? err) };
  }
}

export function renderIndicatorEditorTab(
  host: HTMLElement,
  opts: { onAddToChart: (def: CustomIndicatorDef) => void },
): () => void {
  let editId: string | null = null;
  const listEl = h("div", { class: "qt-dlg-list" });
  const nameIn = h("input", { type: "text", placeholder: "Indicator name", value: "EMA ribbon squeeze", "aria-label": "Indicator name" }) as HTMLInputElement;
  const placeSel = h(
    "select",
    { "aria-label": "Placement" },
    h("option", { value: "overlay", selected: true }, "On price (overlay)"),
    h("option", { value: "pane" }, "Own pane"),
  ) as HTMLSelectElement;
  const codeTa = h("textarea", { class: "botcmd-input", rows: "8", spellcheck: "false", "aria-label": "Indicator script" }) as HTMLTextAreaElement;
  codeTa.value = CUSTOM_IND_TEMPLATE;
  const errEl = h("div", { class: "bad small" });

  codeTa.addEventListener("keydown", (e: Event) => {
    const ke = e as KeyboardEvent;
    if (ke.key !== "Tab") return;
    ke.preventDefault();
    const start = codeTa.selectionStart;
    const end = codeTa.selectionEnd;
    codeTa.value = `${codeTa.value.slice(0, start)}  ${codeTa.value.slice(end)}`;
    codeTa.selectionStart = codeTa.selectionEnd = start + 2;
  });

  const paintList = () => {
    const items = loadCustomIndicators();
    if (!items.length) {
      return clear(listEl, h("p", { class: "dim small" }, "No saved custom indicators yet."));
    }
    clear(
      listEl,
      ...items.map((item) =>
        h(
          "div",
          { class: "qt-cat-row" },
          h("span", {}, h("strong", {}, item.name), " ", h("span", { class: "dim small" }, item.overlay ? "on price" : "own pane")),
          h(
            "span",
            { class: "hk-acts" },
            h(
              "button",
              {
                type: "button",
                class: "mini",
                onclick: () => {
                  editId = item.id;
                  nameIn.value = item.name;
                  placeSel.value = item.overlay ? "overlay" : "pane";
                  codeTa.value = item.code;
                  errEl.textContent = "";
                },
              },
              "Edit",
            ),
            h("button", { type: "button", class: "mini", onclick: () => opts.onAddToChart(item) }, "Add to chart"),
            h("button", { type: "button", class: "mini", onclick: () => deleteCustomIndicator(item.id) }, "Delete"),
          ),
        ),
      ),
    );
  };

  const saveDef = (addAfter: boolean) => {
    errEl.textContent = "";
    const def: CustomIndicatorDef = {
      id: editId ?? `custom:${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      name: nameIn.value.trim() || "My indicator",
      overlay: placeSel.value !== "pane",
      code: codeTa.value,
      updatedAt: Date.now(),
    };
    const test = evaluateCustomIndicator(def, [
      { time: 1, open: 10, high: 11, low: 9, close: 10.5, volume: 100 },
      { time: 2, open: 10.5, high: 12, low: 10, close: 11.5, volume: 120 },
    ]);
    if (test.error) {
      errEl.textContent = test.error;
      return;
    }
    editId = def.id;
    upsertCustomIndicator(def);
    paintList();
    if (addAfter) opts.onAddToChart(def);
  };

  const layout = h(
    "div",
    { class: "qt-editor-grid" },
    h(
      "div",
      { class: "qt-editor-left" },
      h(
        "div",
        { class: "qt-param-row" },
        h(
          "button",
          {
            type: "button",
            class: "mini",
            onclick: () => {
              editId = null;
              nameIn.value = "My indicator";
              placeSel.value = "overlay";
              codeTa.value = CUSTOM_IND_TEMPLATE;
              errEl.textContent = "";
            },
          },
          "New indicator",
        ),
        h("span", { class: "small dim" }, "Saved locally; unlimited indicators per chart"),
      ),
      listEl,
    ),
    h(
      "div",
      { class: "qt-editor-right" },
      h(
        "div",
        { class: "qt-param-row" },
        nameIn,
        placeSel,
        h("button", { type: "button", class: "mini", onclick: () => saveDef(false) }, "Save"),
        h("button", { type: "button", class: "mini primary", onclick: () => saveDef(true) }, "Save and add to chart"),
      ),
      codeTa,
      errEl,
    ),
  );

  const onEvt = () => paintList();
  if (typeof window !== "undefined") window.addEventListener(CUSTOM_IND_EVENT, onEvt);
  clear(host, layout);
  paintList();
  return () => {
    if (typeof window !== "undefined") window.removeEventListener(CUSTOM_IND_EVENT, onEvt);
  };
}
