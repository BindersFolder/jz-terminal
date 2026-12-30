import { get, post, errorOf } from "../api";
import { h, clear, hint, note } from "../ui";
import { toggle } from "../toggle";
import { BROKERS, CHIP_FIELDS, FIELD_WORDS, setShown, shownOf, type ChipField, type Shown } from "../acctshown";
import { modeWord, stripSees, type Acct } from "../money";

const EXPLAIN =
  "A hidden broker or account is gone from every page, list and total, and comes back with its switch here. It changes no order, check, size or limit, and every browser shows the same.";

/** The rows in the chips' order: the kept order first, the rest in the strip's. */
export function rowsInOrder(s: Shown, accts: Acct[]): Acct[] {
  const at = (k: string) => {
    const i = s.order.indexOf(k);
    return i < 0 ? s.order.length : i;
  };
  return accts.map((a, i) => ({ a, i })).sort((x, y) => at(x.a.key) - at(y.a.key) || x.i - y.i).map((x) => x.a);
}

/** The order after moving one account a step up (-1) or down (1). */
export function moved(s: Shown, accts: Acct[], key: string, step: -1 | 1): string[] {
  const keys = rowsInOrder(s, accts).map((a) => a.key);
  const i = keys.indexOf(key);
  const j = i + step;
  if (i < 0 || j < 0 || j >= keys.length) return keys;
  [keys[i], keys[j]] = [keys[j], keys[i]];
  return keys;
}

const flip = (v: string[], x: string, on: boolean) => (on ? [...v.filter((y) => y !== x), x] : v.filter((y) => y !== x));

function fieldBoxes(off: string[], name: string, change: (off: string[]) => void): HTMLElement {
  return h(
    "span",
    { class: "shown-fields", role: "group", "aria-label": name },
    ...CHIP_FIELDS.map((f: ChipField) => {
      const box = h("input", { type: "checkbox", checked: !off.includes(f) }) as HTMLInputElement;
      box.addEventListener("change", () => change(flip(off, f, !box.checked)));
      return h("label", {}, box, " ", FIELD_WORDS[f]);
    }),
  );
}

/** Setup's Accounts shown: brokers and accounts hidden, and the top bar's chips. */
export function accountsShownPanel(): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  let s: Shown = shownOf(null);
  let accts: Acct[] = [];
  let open = "";
  // One POST at a time, each the whole setting: a click while one is on its way is sent after it, the newest only.
  let sending = false;
  let waiting: Shown | null = null;
  let good: Shown = s;
  const save = async (next: Shown) => {
    s = next;
    draw();
    if (sending) {
      waiting = next;
      return;
    }
    sending = true;
    let r: any;
    let e: string | null = null;
    try {
      for (let body: Shown | null = next; body; body = waiting, waiting = null) {
        r = await post("/api/setup/accounts-shown", body);
        e = errorOf(r);
        if (!e) good = shownOf(r.data?.shown);
      }
    } finally {
      sending = false;
    }
    if (e) {
      s = good;
      setShown(good);
      draw();
      return clear(msg, note(e, "bad"));
    }
    clear(msg);
    s = good;
    setShown(r.data?.shown);
    draw();
    const a = await get("/api/accounts");
    if (!errorOf(a) && Array.isArray(a.data?.accounts)) stripSees(a.data);
  };
  const listed = () => accts.filter((a) => !s.brokers.includes(a.broker));
  const row = (a: Acct) => {
    const own = s.fields_by[a.key];
    const up = h("button", { type: "button", class: "btn mini", "aria-label": `Move ${a.label} up`, onclick: () => void save({ ...s, order: moved(s, listed(), a.key, -1) }) }, "↑");
    const down = h("button", { type: "button", class: "btn mini", "aria-label": `Move ${a.label} down`, onclick: () => void save({ ...s, order: moved(s, listed(), a.key, 1) }) }, "↓");
    const fieldsBtn = h("button", { type: "button", class: "btn mini", "aria-expanded": String(open === a.key), onclick: () => ((open = open === a.key ? "" : a.key), draw()) }, "Fields");
    const ownBox = h("input", { type: "checkbox", checked: !!own }) as HTMLInputElement;
    ownBox.addEventListener("change", () => {
      const by = { ...s.fields_by };
      if (ownBox.checked) by[a.key] = [...s.fields_off];
      else delete by[a.key];
      void save({ ...s, fields_by: by });
    });
    return h(
      "div",
      { class: "shown-row", "data-key": a.key },
      h("span", { class: a.live ? "bad" : "" }, `${a.label} · ${modeWord(a)}`),
      toggle({ name: `${a.label} shown`, label: "Shown", on: !s.accounts.includes(a.key), onToggle: () => void save({ ...s, accounts: flip(s.accounts, a.key, !s.accounts.includes(a.key)) }) }),
      toggle({ name: `${a.label} chip`, label: "Chip", on: !s.chips_off.includes(a.key), onToggle: () => void save({ ...s, chips_off: flip(s.chips_off, a.key, !s.chips_off.includes(a.key)) }) }),
      up,
      down,
      fieldsBtn,
      open === a.key
        ? h(
            "span",
            { class: "shown-own" },
            h("label", {}, ownBox, " Own fields "),
            own ? fieldBoxes(own, `${a.label} chip fields`, (off) => void save({ ...s, fields_by: { ...s.fields_by, [a.key]: off } })) : null,
          )
        : null,
    );
  };
  const draw = () =>
    clear(
      body,
      h("div", { class: "shown-row" }, ...BROKERS.map((b) => toggle({ name: `${b} shown`, label: b, on: !s.brokers.includes(b), onToggle: () => void save({ ...s, brokers: flip(s.brokers, b, !s.brokers.includes(b)) }) }))),
      h("div", { class: "shown-row" }, h("span", { class: "dim" }, "Chip fields"), fieldBoxes(s.fields_off, "Chip fields", (off) => void save({ ...s, fields_off: off }))),
      accts.length ? h("div", { class: "shown-list" }, ...rowsInOrder(s, listed()).map(row)) : h("p", { class: "dim" }, "No accounts read yet."),
    );
  void get("/api/accounts").then((r) => {
    const e = errorOf(r);
    if (e) return clear(body, note(e, "bad"));
    accts = Array.isArray(r.data?.accounts) ? r.data.accounts : [];
    s = good = shownOf(r.data?.shown);
    setShown(r.data?.shown);
    draw();
  });
  return h("section", { class: "panel shown-panel" }, h("h3", {}, "ACCOUNTS SHOWN", hint(EXPLAIN, "Accounts shown")), body, msg);
}
