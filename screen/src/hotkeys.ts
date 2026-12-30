import { getActiveChart } from "./chart";
import { toggleFullChart } from "./fullchart";
import { clear, h, note, panelHint } from "./ui";
import { orderNotice } from "./orderreq";
import { aimedPad, NOTHING_SENT, padPress, type PadPress } from "./padpress";
import { touchedTicket } from "./stageorder";

export type HotkeyActionId =
  | "chart.zoomIn"
  | "chart.zoomOut"
  | "chart.fit"
  | "chart.panLeft"
  | "chart.panRight"
  | "chart.tfPrev"
  | "chart.tfNext"
  | "chart.toggleExt"
  | "chart.full"
  | "trade.sizeUp"
  | "trade.sizeDown"
  | "trade.priceUp"
  | "trade.priceDown"
  | "trade.buy"
  | "trade.sell"
  | "trade.preview"
  | "trade.preset25"
  | "trade.preset50"
  | "trade.preset100"
  | "trade.sell50"
  | "trade.sell100"
  | PadKeyId
  | "cmd.focus";

/** The 16 Buy and Sell keys of the pad: one press is the whole order. */
export type PadKeyId =
  | "pad.buy10pct"
  | "pad.buy25pct"
  | "pad.buy50pct"
  | "pad.buy75pct"
  | "pad.buy100pct"
  | "pad.buy10"
  | "pad.buy25"
  | "pad.buy50"
  | "pad.buy100"
  | "pad.buy500"
  | "pad.buy1000"
  | "pad.sell10pct"
  | "pad.sell25pct"
  | "pad.sell50pct"
  | "pad.sell75pct"
  | "pad.sell100pct";

/** Each key as it is on the pad, with what it asks for. A buy's `over` is the one its own Webull key has. */
export const PAD_KEYS: Record<PadKeyId, { bind: string; label: string; press: PadPress }> = {
  "pad.buy10pct": { bind: "Ctrl+S", label: "Buy 10%", press: { side: "buy", percent: 10, over: 0.05 } },
  "pad.buy25pct": { bind: "Ctrl+B", label: "Buy 25%", press: { side: "buy", percent: 25, over: 0.05 } },
  "pad.buy50pct": { bind: "Ctrl+N", label: "Buy 50%", press: { side: "buy", percent: 50, over: 0.05 } },
  "pad.buy75pct": { bind: "Ctrl+Z", label: "Buy 75%", press: { side: "buy", percent: 75, over: 0.05 } },
  "pad.buy100pct": { bind: "Ctrl+H", label: "Buy 100%", press: { side: "buy", percent: 100, over: 0.02 } },
  "pad.buy10": { bind: "Shift+!", label: "Buy 10 Shares", press: { side: "buy", qty: 10, over: 0.05 } },
  "pad.buy25": { bind: "Shift+#", label: "Buy 25 Shares", press: { side: "buy", qty: 25, over: 0.05 } },
  "pad.buy50": { bind: "Shift+$", label: "Buy 50 Shares", press: { side: "buy", qty: 50, over: 0.05 } },
  "pad.buy100": { bind: "Shift+^", label: "Buy 100 Shares", press: { side: "buy", qty: 100, over: 0.05 } },
  "pad.buy500": { bind: "Shift+&", label: "Buy 500 Shares", press: { side: "buy", qty: 500, over: 0.07 } },
  "pad.buy1000": { bind: "Shift+*", label: "Buy 1,000 Shares", press: { side: "buy", qty: 1000, over: 0.05 } },
  "pad.sell10pct": { bind: "Ctrl+O", label: "Sell 10%", press: { side: "sell", percent: 10 } },
  "pad.sell25pct": { bind: "Shift+S", label: "Sell 25%", press: { side: "sell", percent: 25 } },
  "pad.sell50pct": { bind: "Shift+F", label: "Sell 50%", press: { side: "sell", percent: 50 } },
  "pad.sell75pct": { bind: "Ctrl+1", label: "Sell 75%", press: { side: "sell", percent: 75 } },
  "pad.sell100pct": { bind: "Shift+(", label: "Sell 100%", press: { side: "sell", percent: 100 } },
};
const PAD_IDS = Object.keys(PAD_KEYS) as PadKeyId[];
const isPad = (id: HotkeyActionId): id is PadKeyId => id in PAD_KEYS;

export interface HotkeySteps {
  dollar: number;
  percent: number;
  shares: number;
  price: number;
  zoom: number;
}

export interface HotkeyConfig {
  enabled: boolean;
  bindings: Record<HotkeyActionId, string>;
  steps: HotkeySteps;
}

export interface ActionDef {
  id: HotkeyActionId;
  group: "Chart / Knob 1" | "Trade / Knob 2 & VSD Pad" | "One Press Sends";
  label: string;
}

export const ACTIONS: ActionDef[] = [
  { id: "chart.zoomIn", group: "Chart / Knob 1", label: "Zoom In Chart (Knob 1 CW)" },
  { id: "chart.zoomOut", group: "Chart / Knob 1", label: "Zoom Out Chart (Knob 1 CCW)" },
  { id: "chart.fit", group: "Chart / Knob 1", label: "Reset Zoom / Fit Chart (Knob 1 Click)" },
  { id: "chart.panLeft", group: "Chart / Knob 1", label: "Pan Left" },
  { id: "chart.panRight", group: "Chart / Knob 1", label: "Pan Right" },
  { id: "chart.tfPrev", group: "Chart / Knob 1", label: "Shorter Timeframe" },
  { id: "chart.tfNext", group: "Chart / Knob 1", label: "Longer Timeframe" },
  { id: "chart.toggleExt", group: "Chart / Knob 1", label: "Toggle Extended Hours (EXT)" },
  { id: "chart.full", group: "Chart / Knob 1", label: "Full Chart (Esc Goes Back)" },
  { id: "trade.sizeUp", group: "Trade / Knob 2 & VSD Pad", label: "Increase Trade $ / % / Shares (Knob 2 CW)" },
  { id: "trade.sizeDown", group: "Trade / Knob 2 & VSD Pad", label: "Decrease Trade $ / % / Shares (Knob 2 CCW)" },
  { id: "trade.priceUp", group: "Trade / Knob 2 & VSD Pad", label: "Nudge Limit Price Up" },
  { id: "trade.priceDown", group: "Trade / Knob 2 & VSD Pad", label: "Nudge Limit Price Down" },
  { id: "trade.buy", group: "Trade / Knob 2 & VSD Pad", label: "Select BUY Side (VSD Key)" },
  { id: "trade.sell", group: "Trade / Knob 2 & VSD Pad", label: "Select SELL Side (VSD Key)" },
  { id: "trade.preview", group: "Trade / Knob 2 & VSD Pad", label: "Run Preview (Safe, No Auto-Send)" },
  { id: "trade.preset25", group: "Trade / Knob 2 & VSD Pad", label: "Quick Size Preset 1 (VSD Key)" },
  { id: "trade.preset50", group: "Trade / Knob 2 & VSD Pad", label: "Quick Size Preset 2 (VSD Key)" },
  { id: "trade.preset100", group: "Trade / Knob 2 & VSD Pad", label: "Quick Size Preset 3 (VSD Key)" },
  { id: "trade.sell50", group: "Trade / Knob 2 & VSD Pad", label: "Sell 50% of Position (Preview, VSD Key)" },
  { id: "trade.sell100", group: "Trade / Knob 2 & VSD Pad", label: "Sell 100% of Position (Preview, VSD Key)" },
  { id: "cmd.focus", group: "Trade / Knob 2 & VSD Pad", label: "Focus Command Bar" },
  ...PAD_IDS.map((id): ActionDef => ({ id, group: "One Press Sends", label: PAD_KEYS[id].label })),
];

export const HOTKEYS_KEY = "jz.hotkeys.v1";

export const DEFAULT_CONFIG: HotkeyConfig = {
  enabled: true,
  bindings: {
    "chart.zoomIn": "=",
    "chart.zoomOut": "-",
    "chart.fit": "0",
    "chart.panLeft": "Alt+ArrowLeft",
    "chart.panRight": "Alt+ArrowRight",
    "chart.tfPrev": "[",
    "chart.tfNext": "]",
    "chart.toggleExt": "Alt+E",
    "chart.full": "F",
    "trade.sizeUp": "Alt+=",
    "trade.sizeDown": "Alt+-",
    "trade.priceUp": "Alt+Shift+ArrowUp",
    "trade.priceDown": "Alt+Shift+ArrowDown",
    "trade.buy": "Alt+B",
    "trade.sell": "Alt+S",
    "trade.preview": "Alt+P",
    "trade.preset25": "Alt+1",
    "trade.preset50": "Alt+2",
    "trade.preset100": "Alt+3",
    "trade.sell50": "Alt+Shift+5",
    "trade.sell100": "Alt+Shift+0",
    "cmd.focus": "/",
    ...(Object.fromEntries(PAD_IDS.map((id) => [id, PAD_KEYS[id].bind])) as Record<PadKeyId, string>),
  },
  steps: {
    dollar: 100,
    percent: 5,
    shares: 10,
    price: 0.05,
    zoom: 0.2,
  },
};

const MODS = ["Ctrl", "Alt", "Shift", "Meta"];

/** A key as a press names it: its modifiers in that order. "Shift+Alt+5" was written so, and kept so, and no press reads that way. */
function inOrder(bind: string): string {
  const parts = bind.split("+");
  const mods = parts.slice(0, -1);
  return mods.length > 1 && mods.every((m) => MODS.includes(m)) ? [...MODS.filter((m) => mods.includes(m)), parts[parts.length - 1]].join("+") : bind;
}

export function loadHotkeyConfig(): HotkeyConfig {
  try {
    const raw = localStorage.getItem(HOTKEYS_KEY);
    if (!raw) return structuredClone(DEFAULT_CONFIG);
    const parsed = JSON.parse(raw) as Partial<HotkeyConfig>;
    const saved: Partial<HotkeyConfig["bindings"]> = parsed.bindings ?? {};
    const bindings = { ...DEFAULT_CONFIG.bindings, ...saved };
    // A key already given to something stays with it: a newer action that would use it has none until one is recorded.
    for (const id of Object.keys(bindings) as HotkeyActionId[]) if (!(id in saved) && Object.values(saved).includes(bindings[id])) bindings[id] = "";
    for (const id of Object.keys(bindings) as HotkeyActionId[]) {
      const own = inOrder(bindings[id]);
      if (own !== bindings[id]) bindings[id] = Object.values(bindings).includes(own) ? "" : own;
    }
    return {
      enabled: parsed.enabled !== false,
      bindings,
      steps: { ...DEFAULT_CONFIG.steps, ...(parsed.steps ?? {}) },
    };
  } catch {
    return structuredClone(DEFAULT_CONFIG);
  }
}

export function saveHotkeyConfig(cfg: HotkeyConfig) {
  try {
    localStorage.setItem(HOTKEYS_KEY, JSON.stringify(cfg));
  } catch {
  }
}

export function eventToCombo(e: KeyboardEvent): string {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return "";
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Meta");

  let key = e.key;
  if (key === " ") key = "Space";
  else if (key === "+") key = "=";
  else if (key.length === 1) key = key.toUpperCase();

  return [...mods, key].join("+");
}

const KEY_SIGNS: Record<string, string> = {
  Minus: "-", Equal: "=", BracketLeft: "[", BracketRight: "]", Slash: "/", Backslash: "\\", Comma: ",", Period: ".", Semicolon: ";", Quote: "'", Backquote: "`",
};

/** On a Mac, Option makes another sign of a key (Option+B is ∫): the press by the key itself, or "" where that says nothing more. */
export function keyCombo(e: KeyboardEvent): string {
  if (!e.altKey || /^[a-z0-9]$/i.test(e.key)) return "";
  const key = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code ?? "");
  const sign = key ? (key[1] ?? key[2]) : KEY_SIGNS[e.code ?? ""];
  return sign ? [e.ctrlKey && "Ctrl", "Alt", e.shiftKey && "Shift", e.metaKey && "Meta", sign].filter(Boolean).join("+") : "";
}

/** Where a person writes text, an Option sign is part of it. */
function writingText(el: Element | null): boolean {
  return !!el && (el.tagName === "TEXTAREA" || (el as HTMLElement).isContentEditable === true);
}

function isEditableTarget(el: Element | null): boolean {
  if (!el) return false;
  const tag = el.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return true;
  return (el as HTMLElement).isContentEditable === true;
}

function isFunctionPadKey(combo: string): boolean {
  return /^(?:(?:Ctrl|Alt|Shift|Meta)\+)*F(1[3-9]|2[0-4])$/.test(combo);
}

const TRADE_ROOTS = ".qt-compact, .dt-tile, form.ticket";

function activeTradeRoot(): Element | null {
  const active = document.activeElement;
  const fromFocus = active?.closest?.(TRADE_ROOTS);
  if (fromFocus) return fromFocus;
  const tickets = [...document.querySelectorAll(".qt-compact")];
  // With several tickets open, only the one touched last: never the first on the page.
  if (tickets.length > 1) {
    const own = touchedTicket();
    return (own instanceof Element && tickets.find((t) => t === own || own.contains(t) || t.contains(own))) || null;
  }
  return tickets[0] ?? document.querySelector("form.ticket") ?? document.querySelector(".dt-tile");
}

function roundClean(x: number, dp = 4): number {
  const k = 10 ** dp;
  return Math.round(x * k) / k;
}

/** Each ticket's own names for its size box: Interactive Brokers, Alpaca and Webull, Schwab. */
const SIZE_NAMES = ["dollars", "shares", "qty", "quantity", "notional", "percent"];
const SIZE_ROOTS = `${TRADE_ROOTS}, .oe-wrap`;

/** A size box a person can type in now. A ticket hides the row of a unit not picked, not the box in it. */
function openSizeBox(el: Element | null): HTMLInputElement | null {
  if (!(el instanceof HTMLInputElement) || !SIZE_NAMES.includes(el.name) || el.type === "hidden") return null;
  return el.disabled || el.readOnly || el.closest("[hidden]") ? null : el;
}

/** The size box clicked in, or the one the ticket shows. */
function sizeBoxOf(root: Element): HTMLInputElement | null {
  const at = document.activeElement;
  const clicked = at && root.contains(at) ? openSizeBox(at) : null;
  if (clicked) return clicked;
  for (const name of SIZE_NAMES)
    for (const el of root.querySelectorAll(`input[name="${name}"]`)) {
      const open = openSizeBox(el);
      if (open) return open;
    }
  return null;
}

/**
 * The big step from a size, as Webull's Quantity box takes it: ones under 10, tens under 100, hundreds under 1,000,
 * thousands under 10,000, then ten thousands. Going down just over an edge it is the smaller one: 100 to 90.
 */
export function bigStep(cur: number, dir: 1 | -1): number {
  const step = cur < 10 ? 1 : cur < 100 ? 10 : cur < 1000 ? 100 : cur < 10000 ? 1000 : 10000;
  return dir < 0 && step > 1 && cur * 10 < step * 11 ? step / 10 : step;
}

function moveSize(box: HTMLInputElement, dir: 1 | -1, stepAt: (cur: number, unit: "dollar" | "percent" | "shares") => number): boolean {
  const unit = box.name === "percent" ? "percent" : box.name === "dollars" || box.name === "notional" ? "dollar" : "shares";
  const cur = Number(box.value.replace(/[,\s]/g, ""));
  // Not a number: left as typed.
  if (!Number.isFinite(cur)) return false;
  const next = Math.max(0, roundClean(cur + dir * stepAt(cur, unit)));
  box.value = String(unit === "percent" ? Math.min(100, next) : next);
  box.dispatchEvent(new Event("input", { bubbles: true }));
  box.dispatchEvent(new Event("change", { bubbles: true }));
  return true;
}

function nudgeTradeSize(dir: 1 | -1, steps: HotkeySteps): boolean {
  const root = document.activeElement?.closest(SIZE_ROOTS) ?? activeTradeRoot();
  const box = root && sizeBoxOf(root);
  return box ? moveSize(box, dir, (_, unit) => steps[unit]) : false;
}

/** Up and Down in an order's size box take the big steps. Anywhere else they keep their usual work. */
function arrowInSizeBox(combo: string): boolean {
  if (combo !== "ArrowUp" && combo !== "ArrowDown") return false;
  const box = openSizeBox(document.activeElement);
  // A form that writes down a fill sends no order: its box stays as it is.
  if (!box?.closest(SIZE_ROOTS) || box.closest("form.signin")) return false;
  const dir = combo === "ArrowUp" ? 1 : -1;
  return moveSize(box, dir, (cur) => bigStep(cur, dir));
}

function nudgeLimitPrice(dir: 1 | -1, steps: HotkeySteps): boolean {
  const root = activeTradeRoot();
  if (!root) return false;
  const pxIn =
    root.querySelector<HTMLInputElement>('input[name="limit_price"]:not([hidden]):not(:disabled)') ??
    root.querySelector<HTMLInputElement>('input[name="limit"]:not([hidden]):not(:disabled)');
  if (!pxIn) return false;
  const cur = Number(pxIn.value) || 0;
  const step = Math.abs(steps.price) || 0.05;
  const next = Math.max(0.01, cur + dir * step);
  pxIn.value = next < 1 ? next.toFixed(4) : next.toFixed(2);
  pxIn.dispatchEvent(new Event("input", { bubbles: true }));
  pxIn.dispatchEvent(new Event("change", { bubbles: true }));
  return true;
}

function switchTradeSide(side: "BUY" | "SELL"): boolean {
  const root = activeTradeRoot();
  if (!root) return false;
  const qtBtn = root.querySelector<HTMLButtonElement>(`.qt-sidebtn.${side.toLowerCase()}`);
  if (qtBtn) {
    qtBtn.click();
    return true;
  }
  const radio = [...root.querySelectorAll<HTMLInputElement>('input[name="side"]')].find((r) => r.value.toUpperCase() === side);
  if (radio) {
    radio.click();
    return true;
  }
  const seg = [...root.querySelectorAll<HTMLButtonElement>(".seg button")].find((b) => b.textContent?.trim().toUpperCase() === side);
  if (seg) {
    seg.click();
    return true;
  }
  return false;
}

function triggerTradePreview(): boolean {
  const root = activeTradeRoot();
  if (!root) return false;
  const btn = [...root.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")].find(
    (b) => b.textContent?.trim().toLowerCase() === "preview",
  );
  if (!btn) return false;
  btn.click();
  return true;
}

function triggerQuickPreset(index: number): boolean {
  const root = activeTradeRoot();
  if (!root) return false;
  const btns = [...root.querySelectorAll<HTMLButtonElement>(".ot-quick button:not(:disabled), .ticket-sizes button:not(:disabled)")];
  const target = btns[index];
  if (!target) return false;
  target.click();
  return true;
}

function triggerQuickSell(fraction: 0.5 | 1): boolean {
  const root = activeTradeRoot();
  if (!root && document.querySelectorAll(".qt-compact").length > 1) return false;
  if (root && root.classList.contains("dt-tile")) {
    const cls = fraction === 0.5 ? ".dt-sell-half" : ".dt-sell-all";
    const btn = root.querySelector<HTMLButtonElement>(`${cls}:not(:disabled)`);
    if (btn) {
      btn.click();
      return true;
    }
  }
  if (typeof window !== "undefined") {
    const several = document.querySelectorAll(".qt-compact").length > 1;
    window.dispatchEvent(new CustomEvent("station:quick-sell", { detail: { fraction, ...(several ? { owner: root } : {}) } }));
    return true;
  }
  return false;
}

/** The ticket a pad key goes to: the one open, or of several the one tapped last, by itself or by its stock's chart. */
function padRoot(): Element | null {
  const tickets = [...document.querySelectorAll(".qt-compact")];
  const aimed = tickets.length > 1 ? aimedPad(tickets) : undefined;
  return aimed !== undefined ? aimed : activeTradeRoot();
}

const NO_TYPING = new Set(["radio", "checkbox", "button", "submit", "reset", "range", "color", "file", "image"]);
/** What a pad key would type where the keyboard is now: nothing, a sign a ticket's number box never needs, or real writing. */
function padMayGo(combo: string): boolean {
  const el = document.activeElement;
  if (!isEditableTarget(el) || el!.tagName === "SELECT") return true;
  if (el instanceof HTMLInputElement && NO_TYPING.has(el.type)) return true;
  if (!(el instanceof HTMLInputElement) || !el.closest(TRADE_ROOTS)) return false;
  // A letter is part of a stock's symbol, a sign is not.
  return el.getAttribute("inputmode") === "decimal" || el.type === "number" || !/^Shift\+[A-Z]$/.test(combo);
}

const SHIFTED = [")", "!", "@", "#", "$", "%", "^", "&", "*", "("];
/** The press as it is written in the settings, by its sign or, where a sign does not come through with Ctrl or Shift, by the key itself. */
function padCombos(e: KeyboardEvent): string[] {
  const combo = eventToCombo(e);
  const key = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code ?? "");
  if (!combo || !key || e.altKey || e.metaKey || e.ctrlKey === e.shiftKey) return combo ? [combo] : [];
  const own = e.ctrlKey ? `Ctrl+${key[1] ?? key[2]}` : `Shift+${key[1] ?? SHIFTED[Number(key[2])]}`;
  return own === combo ? [combo] : [combo, own];
}

/**
 * The pad's Buy and Sell keys, heard before anything else on the page. One press, one order: a key held down is one press,
 * and nothing goes while keys are being recorded or tried out in the HOTKEYS window, or while a person writes.
 */
export function handlePadKey(e: KeyboardEvent): boolean {
  if (e.defaultPrevented || e.isComposing) return false;
  const combos = padCombos(e);
  if (!combos.length || recordHook || testReadoutHook) return false;
  const cfg = loadHotkeyConfig();
  if (!cfg.enabled) return false;
  const combo = combos.find((c) => PAD_IDS.some((x) => cfg.bindings[x] === c));
  const id = PAD_IDS.find((x) => cfg.bindings[x] === combo);
  if (!combo || !id) return false;
  if (!padMayGo(combo)) {
    // Its letter or sign is seen in the box; with Ctrl nothing would show that the press did not count.
    if (combo.startsWith("Ctrl+") && !e.repeat) orderNotice("Pad key:", note(`You are typing in a box: click the ticket, then press again. ${NOTHING_SENT}`, "warn"));
    return false;
  }
  e.preventDefault();
  e.stopImmediatePropagation();
  if (!e.repeat) runHotkeyAction(id, cfg.steps);
  return true;
}

export function runHotkeyAction(id: HotkeyActionId, steps: HotkeySteps): boolean {
  if (isPad(id)) {
    padPress(padRoot(), PAD_KEYS[id].press);
    return true;
  }
  const ch = getActiveChart();
  switch (id) {
    case "chart.zoomIn":
      return ch?.zoom ? (ch.zoom(1 - Math.min(0.8, Math.max(0.05, steps.zoom))), true) : false;
    case "chart.zoomOut":
      return ch?.zoom ? (ch.zoom(1 + Math.min(2, Math.max(0.05, steps.zoom))), true) : false;
    case "chart.fit":
      return ch?.fit ? (ch.fit(), true) : false;
    case "chart.panLeft":
      return ch?.pan ? (ch.pan(-10), true) : false;
    case "chart.panRight":
      return ch?.pan ? (ch.pan(10), true) : false;
    case "chart.tfPrev":
      return ch?.stepTimeframe ? (ch.stepTimeframe(-1), true) : false;
    case "chart.tfNext":
      return ch?.stepTimeframe ? (ch.stepTimeframe(1), true) : false;
    case "chart.toggleExt":
      return ch?.toggleExt ? (ch.toggleExt(), true) : false;
    case "chart.full":
      return ch ? toggleFullChart(ch.el) : false;
    case "trade.sizeUp":
      return nudgeTradeSize(1, steps);
    case "trade.sizeDown":
      return nudgeTradeSize(-1, steps);
    case "trade.priceUp":
      return nudgeLimitPrice(1, steps);
    case "trade.priceDown":
      return nudgeLimitPrice(-1, steps);
    case "trade.buy":
      return switchTradeSide("BUY");
    case "trade.sell":
      return switchTradeSide("SELL");
    case "trade.preview":
      return triggerTradePreview();
    case "trade.preset25":
      return triggerQuickPreset(0);
    case "trade.preset50":
      return triggerQuickPreset(1);
    case "trade.preset100":
      return triggerQuickPreset(2);
    case "trade.sell50":
      return triggerQuickSell(0.5);
    case "trade.sell100":
      return triggerQuickSell(1);
    case "cmd.focus": {
      const cmd = document.querySelector<HTMLInputElement>("form.cmd input");
      if (!cmd) return false;
      cmd.focus();
      cmd.select();
      return true;
    }
  }
}

let listenerInstalled = false;
let recordHook: ((combo: string) => void) | null = null;
let testReadoutHook: ((combo: string) => void) | null = null;

export function handleGlobalHotkey(e: KeyboardEvent): boolean {
  if (e.defaultPrevented) return false;
  const combo = eventToCombo(e);
  if (!combo) return false;
  if (testReadoutHook) testReadoutHook(combo);
  if (recordHook) {
    e.preventDefault();
    e.stopPropagation();
    const fn = recordHook;
    recordHook = null;
    fn(combo);
    return true;
  }

  const cfg = loadHotkeyConfig();
  if (!cfg.enabled) return false;

  if (/^(?:Ctrl|Meta)\+[CVXAZ]$/.test(combo)) return false;

  if (arrowInSizeBox(combo)) {
    e.preventDefault();
    return true;
  }

  const hasMod = combo.includes("+") || isFunctionPadKey(combo);
  if (!hasMod && isEditableTarget(document.activeElement ?? (e.target as Element | null))) {
    return false;
  }

  const binds = Object.entries(cfg.bindings) as [HotkeyActionId, string][];
  // The sign itself first: a key recorded on a Mac is kept as that sign, and stays with what it was recorded for.
  const byKey = writingText(document.activeElement) ? "" : keyCombo(e);
  const hit = binds.find(([, bind]) => bind === combo) ?? (byKey ? binds.find(([, bind]) => bind === byKey) : undefined);
  // An order's key is handlePadKey's alone, with its own rules on when it may go.
  if (!hit || isPad(hit[0])) return false;
  if (hit[0] === "chart.full" && e.repeat) return false;
  const handled = runHotkeyAction(hit[0], cfg.steps);
  if (handled) e.preventDefault();
  return handled;
}

export function installHotkeys() {
  if (listenerInstalled || typeof window === "undefined") return;
  listenerInstalled = true;
  window.addEventListener("keydown", handlePadKey, true);
  window.addEventListener("keydown", handleGlobalHotkey);
}

export function openHotkeysModal(onClose?: () => void) {
  let cfg = loadHotkeyConfig();
  let recId: HotkeyActionId | null = null;
  const recBtns = new Map<HotkeyActionId, HTMLButtonElement>();
  const bindSpans = new Map<HotkeyActionId, HTMLElement>();
  const tester = h("span", {}, "Press any pad button or turn a knob…");

  const onEsc = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      cleanup();
    }
  };
  if (typeof document !== "undefined") document.addEventListener("keydown", onEsc);

  const cleanup = () => {
    recordHook = null;
    testReadoutHook = null;
    if (typeof document !== "undefined") document.removeEventListener("keydown", onEsc);
    backdrop.remove();
    onClose?.();
  };

  const enabledBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      "aria-pressed": String(cfg.enabled),
      onclick: () => {
        cfg.enabled = !cfg.enabled;
        enabledBtn.textContent = cfg.enabled ? "Enabled" : "Paused";
        enabledBtn.setAttribute("aria-pressed", String(cfg.enabled));
        saveHotkeyConfig(cfg);
      },
    },
    cfg.enabled ? "Enabled" : "Paused",
  );

  const stepField = (label: string, key: keyof HotkeySteps, step: string) => {
    const inp = h("input", {
      type: "number",
      step,
      value: String(cfg.steps[key]),
      "aria-label": label,
      onchange: () => {
        const n = Number(inp.value);
        if (Number.isFinite(n) && n > 0) {
          cfg.steps[key] = n;
          saveHotkeyConfig(cfg);
        }
      },
    }) as HTMLInputElement;
    return h("label", { class: "qt-param" }, label, inp);
  };

  const paintBindings = () => {
    for (const act of ACTIONS) {
      const sp = bindSpans.get(act.id);
      const rb = recBtns.get(act.id);
      if (sp) sp.textContent = cfg.bindings[act.id] || "—";
      if (rb) rb.textContent = recId === act.id ? "Listening…" : "Record";
    }
  };

  const exportBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      onclick: () => {
        const payload = {
          app: "JZ Terminal",
          profile: "VSD Mini Pad + 2-Knob Macro Pad",
          config: cfg,
        };
        const blob = new Blob([JSON.stringify(payload, null, 2)], { type: "application/json" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = "jz-terminal-hotkeys-profile.json";
        a.click();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
      },
    },
    "Export Profile",
  );

  const resetBtn = h(
    "button",
    {
      type: "button",
      class: "mini",
      onclick: () => {
        cfg = structuredClone(DEFAULT_CONFIG);
        saveHotkeyConfig(cfg);
        cleanup();
        openHotkeysModal(onClose);
      },
    },
    "Reset Defaults",
  );

  const rows = (group: ActionDef["group"]) =>
    ACTIONS.filter((a) => a.group === group).map((act) => {
      const bSpan = h("code", { class: "hk-combo" }, cfg.bindings[act.id] || "—");
      const rec = h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            recId = act.id;
            paintBindings();
            recordHook = (combo) => {
              cfg.bindings[act.id] = combo;
              recId = null;
              saveHotkeyConfig(cfg);
              paintBindings();
            };
          },
        },
        "Record",
      ) as HTMLButtonElement;
      const clr = h(
        "button",
        {
          type: "button",
          class: "mini",
          onclick: () => {
            cfg.bindings[act.id] = "";
            saveHotkeyConfig(cfg);
            paintBindings();
          },
        },
        "Clear",
      );
      bindSpans.set(act.id, bSpan);
      recBtns.set(act.id, rec);
      return h("div", { class: "qt-cat-row" }, h("span", {}, act.label), h("span", { class: "hk-acts" }, bSpan, rec, clr));
    });

  testReadoutHook = (combo) => {
    tester.textContent = `Detected: ${combo}`;
  };

  const card = h(
    "div",
    { class: "qt-modal-card", role: "dialog", "aria-modal": "true", "aria-label": "Hotkeys & Macro Pad Studio" },
    h(
      "div",
      { class: "qt-modal-head" },
      h("strong", {}, "Hotkeys · VSD Mini Pad · 2-Knob Studio"),
      h("span", { class: "hk-acts" }, enabledBtn, exportBtn, resetBtn, h("button", { type: "button", class: "mini", onclick: cleanup }, "Done")),
    ),
    h("div", { class: "qt-active-row small" }, h("div", {}, "Tip: Map Knob 1 (CW/CCW/Click) to = / - / 0 for chart zoom & reset, Knob 2 to Alt+= / Alt+- for trade $ / % / shares, and VSD keys to F13–F24 or Alt shortcuts. "), h("div", {}, tester)),
    h(
      "div",
      { class: "qt-param-row" },
      stepField("$ Step", "dollar", "1"),
      stepField("% Step", "percent", "0.5"),
      stepField("Shares Step", "shares", "1"),
      stepField("Price Tick $", "price", "0.01"),
      stepField("Zoom Step (0.1–0.5)", "zoom", "0.05"),
    ),
    h("div", { class: "label" }, "CHART / KNOB 1"),
    h("div", { class: "qt-dlg-list" }, ...rows("Chart / Knob 1")),
    h("div", { class: "label" }, "TRADE / KNOB 2 & VSD MINI PAD"),
    h("div", { class: "qt-dlg-list" }, ...rows("Trade / Knob 2 & VSD Pad")),
    h("div", { class: "label" }, "ONE PRESS SENDS THE ORDER"),
    h("div", { class: "qt-dlg-list" }, ...rows("One Press Sends")),
  );
  const backdrop = h("div", { class: "qt-modal-back" }, card);
  backdrop.addEventListener("click", (e) => {
    if (e.target === backdrop) cleanup();
  });
  document.body.append(backdrop);
}

export function hotkeysButton(): HTMLElement {
  const btn = h("button", { type: "button", class: "mini hk-btn", title: "Hotkeys, VSD Mini Pad & 2-Knob Macro Pad settings" }, "HOTKEYS") as HTMLButtonElement;
  btn.addEventListener("click", () => openHotkeysModal());
  return btn;
}

export function hotkeysPanel(): HTMLElement {
  const statusEl = h("p", { class: "dim small" });
  const paintStatus = () => {
    const c = loadHotkeyConfig();
    clear(
      statusEl,
      `Status: ${c.enabled ? "Enabled" : "Paused"} · Steps: $${c.steps.dollar} / ${c.steps.percent}% / ${c.steps.shares} sh / $${c.steps.price.toFixed(2)} tick / ${Math.round(c.steps.zoom * 100)}% zoom.`,
    );
  };
  paintStatus();
  const openBtn = h(
    "button",
    {
      type: "button",
      onclick: () => openHotkeysModal(paintStatus),
    },
    "Open Hotkeys & Macro Pad Settings",
  );
  return panelHint(
    "HOTKEYS & MACRO PAD",
    "Keyboard shortcuts, VSD Mini Pad, and 2-Knob Macro Pad bindings (saved in this browser). Also available from the HOTKEYS button in the top bar.",
    statusEl,
    h("div", { class: "row" }, openBtn),
  );
}
