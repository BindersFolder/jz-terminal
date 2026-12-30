import { describe, expect, it, vi } from "vitest";
import { deskPoll } from "../src/pages/workspace";
import { fitNow, h, moreButton } from "../src/ui";

/** jsdom lays nothing out: each part gets the place it would have. */
function laid(el: HTMLElement, top: number, wide = 50, words = wide) {
  for (const [k, v] of Object.entries({ offsetTop: top, offsetHeight: 20, clientWidth: wide, scrollWidth: words, offsetParent: document.body })) Object.defineProperty(el, k, { value: v, configurable: true });
  return el;
}

it("a row held to one line shows its more button only when a part wraps or is cut, and that opens and closes", () => {
  const [a, b] = [laid(h("span", {}, "a"), 0), laid(h("span", {}, "b"), 0)];
  const row = h("div", { class: "one-line" }, a, b);
  const more = moreButton(row, "Account");
  row.append(more);
  document.body.append(row);
  fitNow(row);
  expect(row.className).toBe("one-line");
  laid(b, 20);
  fitNow(row);
  expect(row.className).toBe("one-line tight");
  laid(b, 0, 50, 90);
  fitNow(row);
  expect(row.className).toBe("one-line tight");
  more.click();
  expect(row.classList.contains("more")).toBe(true);
  expect(more.getAttribute("aria-expanded")).toBe("true");
  document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  expect(row.classList.contains("more")).toBe(false);
  laid(b, 0);
  fitNow(row);
  expect(row.className).toBe("one-line");
});

it("Tab to a part out of sight opens the row, and leaving the row closes it", () => {
  const [a, b, out] = ["a", "b", "out"].map((w) => h("button", { type: "button" }, w));
  laid(a, 0);
  laid(b, 26);
  const row = h("div", { class: "one-line" }, a, h("span", { style: "display: contents" }, b));
  Object.defineProperty(row, "clientHeight", { value: 24 });
  row.append(moreButton(row, "Account"));
  document.body.append(row, out);
  fitNow(row);
  expect(row.className).toBe("one-line tight");
  a.focus();
  expect(row.classList.contains("more")).toBe(false);
  b.focus();
  expect(row.classList.contains("more")).toBe(true);
  a.focus();
  expect(row.classList.contains("more")).toBe(true);
  out.focus();
  expect(row.classList.contains("more")).toBe(false);
});

it("a refresh of the Desk's warnings keeps their more button, open and in focus, and puts what is wrong first", async () => {
  vi.useFakeTimers();
  let desk: any = { pause: true, connection: { ok: false, problem: "made-up" }, orders: [{}] };
  vi.stubGlobal("fetch", async () => Response.json(desk));
  const root = h("div", {});
  document.body.append(root);
  const poll = deskPoll(root, () => {});
  root.append(poll.head);
  await vi.advanceTimersByTimeAsync(10);
  const alerts = root.querySelector(".ws-alerts") as HTMLElement;
  const more = alerts.querySelector(".more-btn") as HTMLButtonElement;
  expect([...alerts.children].map((n) => n.className.split(" ").pop())).toEqual(["bad", "warn", "more-btn"]);
  more.click();
  more.focus();
  await vi.advanceTimersByTimeAsync(60_000);
  expect(alerts.querySelector(".more-btn")).toBe(more);
  expect(document.activeElement).toBe(more);
  expect(alerts.classList.contains("more") && more.getAttribute("aria-expanded")).toBe("true");
  desk = { connection: { ok: true } };
  await vi.advanceTimersByTimeAsync(60_000);
  expect(alerts.childNodes).toHaveLength(0);
  poll.stop();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the candle's prices over the chart", () => {
  it("lie under the names of orders and positions, and over a plain level's", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const css: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/style.css`, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const z = (sel: string) => Number([...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => m[1].trim() === sel).map((m) => /z-index: (\d+)/.exec(m[2])?.[1]).find(Boolean));
    expect(z(".cv-marks:has(.cv-mark:not(.level, .halt))")).toBeGreaterThan(z(".cv-over"));
    expect(z(".cv-edge")).toBeGreaterThan(z(".cv-over"));
    expect(z(".halt-badge.cv-halt")).toBeGreaterThan(z(".cv-marks"));
  });
});
