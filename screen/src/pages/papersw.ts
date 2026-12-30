import { get, post, errorOf, type Reply } from "../api";
import { h, clear, note, num, hint } from "../ui";
import { toggle } from "../toggle";

export type PaperSwitch = {
  path: string;
  cls: string;
  name: string;
  hint: string;
  onLine: string;
  offLine: string;
  changeOn: string;
  changeOff: string;
  ask: string;
  /** Turns it off in its own way, asking in `ask` where it must first. `done` has why it is not off, or null, and what more to say. */
  off?: (ask: HTMLElement, done: (r: Reply, why: string | null, more: HTMLElement[]) => void) => () => void;
};

export function paperSwitch(o: PaperSwitch, onChange?: () => void): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const load = async () => {
    const r = await get(o.path);
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    const row = (on: boolean, tap: () => void) => h("p", {}, toggle({ name: o.name, label: o.name, on, onToggle: tap }), hint(o.hint, o.name));
    if (r.data.on) {
      const done = async (why: string | null, more: HTMLElement[] = []) => {
        clear(msg, note(why ?? o.changeOff, why ? "bad" : "good"), ...more);
        await load();
        onChange?.();
      };
      const ends = o.off ? h("div", { class: "xl-ask", hidden: true }) : null;
      const off = row(true, ends ? o.off!(ends, (_r, why, more) => void done(why, more)) : async () => done(errorOf(await post(o.path, { on: false }))));
      return clear(body, off, ends, h("p", {}, num(o.onLine, r.data.src)));
    }
    const ask = h("span", { class: o.cls, hidden: true });
    const sw = row(false, () => {
      ask.hidden = false;
    });
    const yes = h("button", { type: "button", class: "primary" }, "Yes, turn on");
    const no = h("button", { type: "button" }, "No");
    yes.addEventListener("click", async () => {
      const r1 = await post(o.path, { on: true, confirm: true });
      clear(msg, note(errorOf(r1) ?? o.changeOn, errorOf(r1) ? "bad" : "good"));
      await load();
      onChange?.();
    });
    no.addEventListener("click", () => {
      ask.hidden = true;
    });
    clear(ask, h("strong", {}, o.ask), yes, " ", no);
    clear(body, sw, h("p", {}, num(o.offLine, r.data.src)), h("p", {}, ask));
  };
  void load();
  return h("div", { class: `paper-switch ${o.cls.replace(/-ask$/, "-switch")}` }, body, msg);
}
