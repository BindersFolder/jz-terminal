import { afterEach, describe, expect, it, vi } from "vitest";
import { fold, h } from "../src/ui";
import { onPage } from "../src/orderreq";
import { styles, wins } from "./csswins";

const soon = () => new Promise((r) => setTimeout(r, 0));
const key = (k: string) => (document.activeElement ?? document.body).dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
const button = (words: string, onclick = () => {}) => h("button", { type: "button", onclick }, words);
const setup = (parts: HTMLElement[], state?: () => any) => {
  const f = fold(parts, "Layout", state);
  const out = button("elsewhere");
  document.body.append(h("div", {}, f.el), out);
  const more = f.el.querySelector(".more-btn") as HTMLButtonElement;
  return { f, out, more, pop: f.el.querySelector(".fold-pop") as HTMLElement, open: () => more.getAttribute("aria-expanded") === "true" };
};
afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("the ⋯ for what is used less", () => {
  it("opens and closes by its button, by Esc and by a press elsewhere, and a press inside leaves it open", async () => {
    const done = vi.fn();
    const act = button("Save as", done);
    const { f, out, more, pop, open } = setup([act]);
    const css = await styles();
    expect([open(), wins(css, pop, "display")]).toEqual([false, "none"]);
    // Never as wide as its row: a press beside the button is a press elsewhere.
    expect(wins(css, f.el, "width")).toBe("max-content");
    more.click();
    expect([open(), wins(css, pop, "display")]).toEqual([true, "flex"]);
    act.dispatchEvent(new Event("pointerdown", { bubbles: true, composed: true }));
    act.click();
    expect([done.mock.calls.length, open()]).toEqual([1, true]);
    act.focus();
    key("Escape");
    expect([open(), document.activeElement]).toEqual([false, more]);
    more.click();
    out.dispatchEvent(new Event("pointerdown", { bubbles: true, composed: true }));
    expect(open()).toBe(false);
    more.click();
    more.click();
    expect(open()).toBe(false);
  });

  it("closes when the keyboard leaves it, and Esc elsewhere moves no focus", () => {
    const act = button("Save as");
    const { out, more, open } = setup([act]);
    more.focus();
    more.click();
    act.focus();
    expect(open()).toBe(true);
    out.focus();
    expect(open()).toBe(false);
    more.click();
    out.blur();
    out.focus();
    key("Escape");
    expect([open(), document.activeElement]).toEqual([false, out]);
  });

  it("what is folded stays on the page: a hotkey's click works, and an order form's guard still finds it", () => {
    const done = vi.fn();
    const act = button("Sync", done);
    const { more } = setup([act]);
    act.click();
    expect(done).toHaveBeenCalledTimes(1);
    expect(onPage(act)).toBe(true);
    more.click();
    more.click();
    expect(onPage(act)).toBe(true);
  });

  it("says on the button what is not as usual, and follows the folded parts by itself", async () => {
    const sync = h("button", { type: "button", "aria-pressed": "true" }, "Sync");
    const pick = h("select", {}, h("option", {}, "all"), h("option", {}, "none")) as HTMLSelectElement;
    const { f, more } = setup([sync, pick], () => (sync.getAttribute("aria-pressed") === "false" ? "Sync off" : pick.value === "none" ? h("span", { class: "warn" }, "no feeds") : null));
    expect([more.textContent, more.getAttribute("aria-label")]).toEqual(["⋯", "Layout: more"]);
    sync.setAttribute("aria-pressed", "false");
    await soon();
    expect([more.textContent, more.getAttribute("aria-label")]).toEqual(["⋯Sync off", "Layout: more, Sync off"]);
    sync.setAttribute("aria-pressed", "true");
    await soon();
    expect(more.textContent).toBe("⋯");
    pick.value = "none";
    pick.dispatchEvent(new Event("change", { bubbles: true }));
    expect(wins(await styles(), more.querySelector(".warn")!, "color")).toBe("var(--warn)");
    pick.value = "all";
    f.say();
    expect(more.textContent).toBe("⋯");
  });

  it("opens in the browser's top layer, inside the window, and stays by its button when the page scrolls", () => {
    const shown: boolean[] = [];
    Object.assign(HTMLElement.prototype, { showPopover() {}, togglePopover: (on: boolean) => shown.push(on) });
    const { f, more, pop, open } = setup([button("Save as")]);
    let top = 100;
    const box = (left: number, y: number, width: number, height: number) => ({ left, top: y, width, height, right: left + width, bottom: y + height }) as DOMRect;
    more.getBoundingClientRect = () => box(window.innerWidth - 30, top, 26, 20);
    pop.getBoundingClientRect = () => box(0, 0, 300, 200);
    f.open();
    f.open();
    expect([open(), shown]).toEqual([true, [true]]);
    expect([parseFloat(pop.style.left) + 300 <= window.innerWidth, pop.style.top]).toEqual([true, "124px"]);
    top = window.innerHeight - 40;
    document.body.dispatchEvent(new Event("scroll"));
    expect(parseFloat(pop.style.top)).toBe(top - 204);
    f.close();
    f.close();
    expect([open(), shown]).toEqual([false, [true, false]]);
    delete (HTMLElement.prototype as any).showPopover;
    delete (HTMLElement.prototype as any).togglePopover;
  });
});
