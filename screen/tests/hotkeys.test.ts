import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { orderEntryPanel } from "../src/panels/orderentry";

const chartMock = vi.hoisted(() => ({
  active: {
    zoom: vi.fn(),
    pan: vi.fn(),
    fit: vi.fn(),
    stepTimeframe: vi.fn(),
    toggleExt: vi.fn(),
  } as any,
}));

vi.mock("../src/chart", () => ({
  getActiveChart: () => chartMock.active,
}));

import {
  DEFAULT_CONFIG,
  HOTKEYS_KEY,
  eventToCombo,
  keyCombo,
  handleGlobalHotkey,
  hotkeysButton,
  hotkeysPanel,
  loadHotkeyConfig,
  runHotkeyAction,
  saveHotkeyConfig,
  bigStep,
} from "../src/hotkeys";

import { useTicket } from "../src/stageorder";

describe("hotkeys, VSD mini pad, and 2-knob macro pad dispatch", () => {
  beforeEach(() => {
    localStorage.clear();
    document.body.innerHTML = "";
    vi.clearAllMocks();
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("normalizes keyboard combos and round-trips hotkey configuration", () => {
    expect(eventToCombo(new KeyboardEvent("keydown", { key: "+" }))).toBe("=");
    expect(eventToCombo(new KeyboardEvent("keydown", { key: "b", altKey: true }))).toBe("Alt+B");
    expect(eventToCombo(new KeyboardEvent("keydown", { key: "F16" }))).toBe("F16");
    expect(eventToCombo(new KeyboardEvent("keydown", { key: "Shift" }))).toBe("");

    const custom = structuredClone(DEFAULT_CONFIG);
    custom.bindings["trade.buy"] = "F13";
    custom.steps.dollar = 250;
    saveHotkeyConfig(custom);

    const loaded = loadHotkeyConfig();
    expect(loaded.bindings["trade.buy"]).toBe("F13");
    expect(loaded.steps.dollar).toBe(250);
    expect(JSON.parse(localStorage.getItem(HOTKEYS_KEY) ?? "{}").steps.dollar).toBe(250);
  });

  // What a Mac's keyboard sends with Option held: the sign it makes, and the key it was made with.
  const mac = (key: string, code: string, more: KeyboardEventInit = {}) =>
    handleGlobalHotkey(new KeyboardEvent("keydown", { key, code, altKey: true, bubbles: true, cancelable: true, ...more }));
  const sells = () => {
    const seen: number[] = [];
    const on = (e: Event) => seen.push((e as CustomEvent).detail.fraction);
    window.addEventListener("station:quick-sell", on);
    return { seen, stop: () => window.removeEventListener("station:quick-sell", on) };
  };

  it("every usual key is written as a press names it", () => {
    for (const [id, bind] of Object.entries(DEFAULT_CONFIG.bindings)) {
      const parts = bind.split("+");
      const key = parts[parts.length - 1];
      const e = new KeyboardEvent("keydown", { key, altKey: parts.includes("Alt"), shiftKey: parts.includes("Shift"), ctrlKey: parts.includes("Ctrl"), metaKey: parts.includes("Meta") });
      expect(`${id} ${eventToCombo(e)}`).toBe(`${id} ${bind}`);
    }
  });

  it("the usual sell and price keys work on a Mac, also from a list kept with their old spelling", () => {
    const old = structuredClone(DEFAULT_CONFIG);
    Object.assign(old.bindings, { "trade.priceUp": "Shift+Alt+ArrowUp", "trade.priceDown": "Shift+Alt+ArrowDown", "trade.sell50": "Shift+Alt+5", "trade.sell100": "Shift+Alt+0", "trade.sizeUp": "F17" });
    for (const kept of [null, old]) {
      localStorage.clear();
      if (kept) saveHotkeyConfig(kept);
      document.body.innerHTML = '<form class="ticket"><input name="qty" value="10"><input name="limit_price" value="2.00"></form>';
      const s = sells();
      expect(mac("\uFB01", "Digit5", { shiftKey: true })).toBe(true);
      expect(mac("\u201A", "Digit0", { shiftKey: true })).toBe(true);
      s.stop();
      expect(s.seen).toEqual([0.5, 1]);
      const px = document.querySelector('input[name="limit_price"]') as HTMLInputElement;
      expect(mac("ArrowUp", "ArrowUp", { shiftKey: true })).toBe(true);
      expect(px.value).toBe("2.05");
      expect(mac("ArrowDown", "ArrowDown", { shiftKey: true })).toBe(true);
      expect(px.value).toBe("2.00");
    }
    expect(loadHotkeyConfig().bindings["trade.sizeUp"]).toBe("F17");
  });

  it("a key recorded on a Mac stays with what it was recorded for, and text being written is left alone", () => {
    const c = structuredClone(DEFAULT_CONFIG);
    c.bindings["trade.sell100"] = "Alt+\u00A1"; // Option+1, as a Mac records it; the usual Alt+1 is a size preset
    saveHotkeyConfig(c);
    const s = sells();
    expect(mac("\u00A1", "Digit1")).toBe(true);
    expect(s.seen).toEqual([1]);
    document.body.innerHTML = "<textarea></textarea>";
    document.querySelector("textarea")!.focus();
    expect(mac("\uFB01", "Digit5", { shiftKey: true })).toBe(false);
    s.stop();
    expect(s.seen).toEqual([1]);
    // A letter typed with Alt elsewhere is that letter, wherever its key lies.
    expect(keyCombo(new KeyboardEvent("keydown", { key: "z", code: "KeyW", altKey: true }))).toBe("");
  });

  it("an old spelling gives way to a key recorded in its place", () => {
    const c = structuredClone(DEFAULT_CONFIG);
    Object.assign(c.bindings, { "trade.sell50": "Shift+Alt+5", "trade.buy": "Alt+Shift+5" });
    saveHotkeyConfig(c);
    expect(loadHotkeyConfig().bindings).toMatchObject({ "trade.buy": "Alt+Shift+5", "trade.sell50": "" });
  });

  it("a key saved for one thing is not taken by a newer action that has it as its usual one", () => {
    const { "chart.full": _, ...older } = DEFAULT_CONFIG.bindings;
    localStorage.setItem(HOTKEYS_KEY, JSON.stringify({ enabled: true, bindings: { ...older, "trade.buy": "F" } }));
    expect(loadHotkeyConfig().bindings).toMatchObject({ "trade.buy": "F", "chart.full": "" });
    localStorage.setItem(HOTKEYS_KEY, JSON.stringify({ enabled: true, bindings: older }));
    expect(loadHotkeyConfig().bindings["chart.full"]).toBe("F");
  });

  it("dispatches chart knob/hotkey commands safely to active chart", () => {
    const steps = DEFAULT_CONFIG.steps;
    expect(runHotkeyAction("chart.zoomIn", steps)).toBe(true);
    expect(chartMock.active.zoom).toHaveBeenCalledWith(0.8);

    expect(runHotkeyAction("chart.zoomOut", steps)).toBe(true);
    expect(chartMock.active.zoom).toHaveBeenCalledWith(1.2);

    expect(runHotkeyAction("chart.fit", steps)).toBe(true);
    expect(chartMock.active.fit).toHaveBeenCalledTimes(1);

    expect(runHotkeyAction("chart.panLeft", steps)).toBe(true);
    expect(chartMock.active.pan).toHaveBeenCalledWith(-10);

    expect(runHotkeyAction("chart.panRight", steps)).toBe(true);
    expect(chartMock.active.pan).toHaveBeenCalledWith(10);

    expect(runHotkeyAction("chart.tfPrev", steps)).toBe(true);
    expect(chartMock.active.stepTimeframe).toHaveBeenCalledWith(-1);

    expect(runHotkeyAction("chart.tfNext", steps)).toBe(true);
    expect(chartMock.active.stepTimeframe).toHaveBeenCalledWith(1);

    expect(runHotkeyAction("chart.toggleExt", steps)).toBe(true);
    expect(chartMock.active.toggleExt).toHaveBeenCalledTimes(1);
  });

  it("nudges trade size/price, switches side, clicks Preview, and never auto-clicks Send", () => {
    const previewSpy = vi.fn();
    const sendSpy = vi.fn();
    const buySpy = vi.fn();
    const sellSpy = vi.fn();
    const presetSpy = vi.fn();

    document.body.innerHTML = `
      <div class="qt-compact">
        <button type="button" class="qt-sidebtn buy">BUY</button>
        <button type="button" class="qt-sidebtn sell">SELL</button>
        <div class="ot-quick">
          <button type="button">$250</button>
          <button type="button">$500</button>
          <button type="button">$1K</button>
        </div>
        <input name="dollars" value="500" />
        <input name="limit_price" value="10.00" />
        <button type="button">Preview</button>
        <button type="button">Send</button>
      </div>
    `;
    const root = document.querySelector(".qt-compact")!;
    root.querySelector<HTMLButtonElement>(".qt-sidebtn.buy")!.addEventListener("click", buySpy);
    root.querySelector<HTMLButtonElement>(".qt-sidebtn.sell")!.addEventListener("click", sellSpy);
    root.querySelectorAll<HTMLButtonElement>(".ot-quick button")[1].addEventListener("click", presetSpy);
    const btns = [...root.querySelectorAll<HTMLButtonElement>("button")];
    btns.find((b) => b.textContent === "Preview")!.addEventListener("click", previewSpy);
    btns.find((b) => b.textContent === "Send")!.addEventListener("click", sendSpy);

    const steps = DEFAULT_CONFIG.steps;
    expect(runHotkeyAction("trade.sizeUp", steps)).toBe(true);
    expect(root.querySelector<HTMLInputElement>('input[name="dollars"]')!.value).toBe("600");

    expect(runHotkeyAction("trade.sizeDown", steps)).toBe(true);
    expect(root.querySelector<HTMLInputElement>('input[name="dollars"]')!.value).toBe("500");

    expect(runHotkeyAction("trade.priceUp", steps)).toBe(true);
    expect(root.querySelector<HTMLInputElement>('input[name="limit_price"]')!.value).toBe("10.05");

    expect(runHotkeyAction("trade.priceDown", steps)).toBe(true);
    expect(root.querySelector<HTMLInputElement>('input[name="limit_price"]')!.value).toBe("10.00");

    expect(runHotkeyAction("trade.buy", steps)).toBe(true);
    expect(buySpy).toHaveBeenCalledTimes(1);

    expect(runHotkeyAction("trade.sell", steps)).toBe(true);
    expect(sellSpy).toHaveBeenCalledTimes(1);

    expect(runHotkeyAction("trade.preset50", steps)).toBe(true);
    expect(presetSpy).toHaveBeenCalledTimes(1);

    expect(runHotkeyAction("trade.preview", steps)).toBe(true);
    expect(previewSpy).toHaveBeenCalledTimes(1);
    expect(sendSpy).not.toHaveBeenCalled();
  });

  it("skips unmodified plain keys inside inputs while allowing Alt/F13-F24 macro pad keys", () => {
    const inp = document.createElement("input");
    document.body.append(inp);
    inp.focus();

    // Plain '=' inside input is NOT hijacked
    const plain = new KeyboardEvent("keydown", { key: "=", cancelable: true });
    expect(handleGlobalHotkey(plain)).toBe(false);
    expect(chartMock.active.zoom).not.toHaveBeenCalled();

    // F13 (macro pad button) DOES fire even while focused inside an input
    const cfg = structuredClone(DEFAULT_CONFIG);
    cfg.bindings["chart.fit"] = "F13";
    saveHotkeyConfig(cfg);
    const f13 = new KeyboardEvent("keydown", { key: "F13", cancelable: true });
    expect(handleGlobalHotkey(f13)).toBe(true);
    expect(chartMock.active.fit).toHaveBeenCalledTimes(1);

    // Ctrl+C clipboard shortcut is never intercepted even if bound
    cfg.bindings["chart.panLeft"] = "Ctrl+C";
    saveHotkeyConfig(cfg);
    const copy = new KeyboardEvent("keydown", { key: "c", ctrlKey: true, cancelable: true });
    expect(handleGlobalHotkey(copy)).toBe(false);
  });

  it("exposes clearly labeled HOTKEYS button and Setup HOTKEYS & MACRO PAD panel that open the modal", () => {
    const btn = hotkeysButton();
    expect(btn.textContent).toBe("HOTKEYS");
    document.body.append(btn);
    btn.click();
    expect(document.querySelector('[aria-label="Hotkeys & Macro Pad Studio"]')).not.toBeNull();
    const done1 = [...document.querySelectorAll("button")].find((b) => b.textContent === "Done")!;
    done1.click();
    expect(document.querySelector('[aria-label="Hotkeys & Macro Pad Studio"]')).toBeNull();

    const panel = hotkeysPanel();
    expect(panel.querySelector("h2")?.firstChild?.textContent).toBe("HOTKEYS & MACRO PAD");
    document.body.append(panel);
    const openBtn = [...panel.querySelectorAll("button")].find((b) => b.textContent === "Open Hotkeys & Macro Pad Settings")!;
    openBtn.click();
    expect(document.querySelector('[aria-label="Hotkeys & Macro Pad Studio"]')).not.toBeNull();
  });

  it("with several tickets open a key acts on the one touched last, and on none before that", () => {
    const one = () => {
      const el = document.createElement("div");
      el.className = "qt-compact";
      el.innerHTML = '<button class="qt-sidebtn sell">SELL</button><input name="qty" value="10"><input name="limit_price" value="5.00"><button>Preview</button>';
      document.body.append(el);
      return el;
    };
    const [a, b] = [one(), one()];
    const pressed: string[] = [];
    for (const [n, el] of [["a", a], ["b", b]] as const) for (const x of el.querySelectorAll("button")) x.addEventListener("click", () => pressed.push(n + x.textContent));
    const sold: unknown[] = [];
    const heard = (e: Event) => sold.push((e as CustomEvent).detail);
    window.addEventListener("station:quick-sell", heard);
    const values = () => [a, b].map((el) => [...el.querySelectorAll("input")].map((x) => x.value).join());
    const all = ["trade.sizeUp", "trade.priceUp", "trade.sell", "trade.preview", "trade.sell50", "trade.sell100"] as const;
    for (const id of all) runHotkeyAction(id, DEFAULT_CONFIG.steps);
    expect([values(), pressed, sold]).toEqual([["10,5.00", "10,5.00"], [], []]);
    useTicket(b);
    for (const id of all) runHotkeyAction(id, DEFAULT_CONFIG.steps);
    expect(values()[0]).toBe("10,5.00");
    expect(values()[1]).not.toBe("10,5.00");
    expect(pressed).toEqual(["bSELL", "bPreview"]);
    expect(sold).toEqual([{ fraction: 0.5, owner: b }, { fraction: 1, owner: b }]);
    window.removeEventListener("station:quick-sell", heard);
  });
});

describe("the big steps", () => {
  it.each([
    [0, 1, 1], [9, 1, 1], [10, 1, 10], [99, 1, 10], [100, 1, 100], [999, 1, 100], [1000, 1, 1000], [9999, 1, 1000], [10000, 1, 10000],
    [9, -1, 1], [10, -1, 1], [11, -1, 10], [20, -1, 10], [100, -1, 10], [109, -1, 10], [110, -1, 100], [1000, -1, 100], [1099, -1, 100], [1100, -1, 1000], [10000, -1, 1000], [10999, -1, 1000], [11000, -1, 10000],
  ] as [number, 1 | -1, number][])("from %d going %d is %d, as in Webull's box", (cur, dir, step) => expect(bigStep(cur, dir)).toBe(step));

  it("leaves the box of a form that writes down a fill, and words that are not a number", () => {
    document.body.innerHTML = '<form class="ticket signin"><input name="shares" value="100"></form><form class="ticket"><input name="qty" value="abc"></form>';
    for (const el of document.querySelectorAll("input")) {
      el.focus();
      expect(handleGlobalHotkey(new KeyboardEvent("keydown", { key: "ArrowUp", cancelable: true }))).toBe(false);
    }
    expect([...document.querySelectorAll("input")].map((i) => i.value)).toEqual(["100", "abc"]);
  });
});

describe("the dials in the Order Entry panel", () => {
  it("move its own Quantity, not the ticket beside it", async () => {
    vi.stubGlobal("fetch", async () => new Response("{}", { status: 200 }));
    document.body.innerHTML = '<form class="ticket"><input name="qty" value="500"></form>';
    const oe: any = orderEntryPanel({ symbol: "SPY" });
    document.body.append(oe.el ?? oe);
    await new Promise((r) => setTimeout(r, 0));
    const c = structuredClone(DEFAULT_CONFIG);
    c.bindings["trade.sizeUp"] = "F17";
    c.steps.shares = 1;
    saveHotkeyConfig(c);
    const turn = (key: string) => handleGlobalHotkey(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    const q = document.querySelector('.oe-wrap input[aria-label="Quantity"]') as HTMLInputElement;
    q.value = "100";
    q.focus();
    expect(turn("ArrowUp")).toBe(true);
    expect(turn("F17")).toBe(true);
    expect(q.value).toBe("201");
    expect((document.querySelector("form.ticket input") as HTMLInputElement).value).toBe("500");
    vi.unstubAllGlobals();
  });
});
