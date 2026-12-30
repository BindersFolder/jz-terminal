// @ts-ignore: no node types here
import { readdirSync, readFileSync } from "node:fs";
import { afterEach, expect, it, vi } from "vitest";
import { askText, askYes } from "../src/asknow";

const box = () => document.querySelector<HTMLFormElement>(".ask-now");
const press = (words: string) => [...box()!.querySelectorAll("button")].find((b) => b.textContent === words)!.click();
const inApp = () => ((window as any).ipc = { postMessage() {} });

afterEach(() => {
  delete (window as any).ipc;
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

it("in a browser its own box asks", async () => {
  const ask = vi.spyOn(window, "confirm").mockReturnValue(true);
  expect(await askYes("Delete this?")).toBe(true);
  expect(ask).toHaveBeenCalledWith("Delete this?");
  expect(box()).toBeNull();
});

it("in the Mac app the question stands on the page: Yes is yes, Cancel, Esc and a stray Enter are not", async () => {
  inApp();
  const own = vi.spyOn(window, "confirm");
  const yes = askYes("Turn Webull LIVE trading on? REAL MONEY.");
  expect(box()!.textContent).toContain("Turn Webull LIVE trading on? REAL MONEY.");
  expect(document.activeElement?.textContent).toBe("Cancel");
  press("Yes");
  expect(await yes).toBe(true);
  expect(box()).toBeNull();

  const no = askYes("Again?");
  press("Cancel");
  expect(await no).toBe(false);

  const hot = vi.fn();
  window.addEventListener("keydown", hot);
  const esc = askYes("And now?");
  document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "b", bubbles: true }));
  document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  expect(await esc).toBe(false);
  expect(hot).not.toHaveBeenCalled();
  window.removeEventListener("keydown", hot);
  expect(own).not.toHaveBeenCalled();
});

it("a second question takes the first one away as Cancel, and a name can be typed", async () => {
  inApp();
  const first = askYes("First?");
  const name = askText("Name?", "old");
  expect(await first).toBe(false);
  expect(document.querySelectorAll(".ask-now").length).toBe(1);
  box()!.querySelector("input")!.value = "new";
  press("OK");
  expect(await name).toBe("new");
});

it("no page asks with the browser's own box past this one", () => {
  const files = (d: string): string[] => readdirSync(d, { withFileTypes: true }).flatMap((e: any) => (e.isDirectory() ? files(`${d}/${e.name}`) : e.name.endsWith(".ts") ? [`${d}/${e.name}`] : []));
  const own = files("src").filter((f) => !f.endsWith("/asknow.ts") && /(?<![\w.])confirm\(["'`]|window\.(confirm|prompt|alert)\(|(?<![\w.])prompt\(["'`]/.test(readFileSync(f, "utf8")));
  expect(own).toEqual([]);
});
