import { h, hint } from "./ui";
import { moneyPopup } from "./moneyPopup";
import { price } from "./fmt";
import { chipFields, chipOrder, onShown, shownNow, type ChipField } from "./acctshown";
import { ageWords, availability, identity, isOld, moneyMode, onAccounts, shortName, signed, tone, viewTitle, type Acct } from "./money";

export function chipName(a: Acct): string {
  return moneyMode(a) + " " + shortName(a);
}

export const OWN_ONLY = "Orders placed in the broker's app are not in it.";

/** Schwab and Kalshi: this program's own working orders in the account, as the strip's Working Orders counts them. */
export function ownWorking(a: Acct): number | null {
  return (a.broker === "Schwab" || a.broker === "Kalshi") && a.orders ? a.orders.working : null;
}

function ageOf(s: number | null | undefined, since_s: number): string {
  if (typeof s !== "number") return "not read";
  const t = s + Math.max(0, Math.floor(since_s));
  return t < 60 ? `${t} s ago` : t < 3600 ? `${Math.floor(t / 60)} min ago` : `${Math.floor(t / 3600)} h ago`;
}

/** One field of a chip: its words, its tone and its source. "–" where the broker gave none or it was not read. */
export function chipField(a: Acct, f: ChipField): { words: string; cls: string; src: string } {
  const pnl = (k: string) => a.pnls.find((p) => p.key === k) ?? null;
  switch (f) {
    case "bp": {
      const bp = availability(a);
      return { words: bp.label + " " + bp.value, cls: "", src: bp.src };
    }
    case "open":
    case "day": {
      const p = pnl(f);
      const name = f === "open" ? "Open" : "Day";
      return p ? { words: `${name} ${signed(p.dollars)}${p.worked ? " ≈" : ""}`, cls: tone(p.dollars), src: p.src } : { words: `${name} –`, cls: "", src: "not given by this broker's read" };
    }
    case "positions":
      return a.positions_read ? { words: `Pos ${a.positions.length}`, cls: "", src: a.positions_src } : { words: "Pos –", cls: "", src: "positions not read here" };
    case "working": {
      if (a.working_read) return { words: `Wkg ${(a.working ?? []).length}`, cls: "", src: a.working_src ?? "" };
      const own = ownWorking(a);
      return own !== null ? { words: `Wkg ${own}`, cls: "", src: `${a.orders?.src ?? ""}; ${OWN_ONLY}` } : { words: "Wkg –", cls: "", src: "working orders not read here" };
    }
  }
}

function field(a: Acct, f: ChipField) {
  const { words, cls, src } = chipField(a, f);
  const [label, ...rest] = words.split(" ");
  const title = [a.pnls.find(p => p.key === f)?.label, src, f === "positions" ? a.positions_read_at : f === "working" ? a.working_read_at : a.read_at].filter(Boolean).join(" · ");
  return h("span", { class: "chip-f" + (f === "bp" ? "" : " chip-more"), title, "data-f": f },
    label + " ", h("span", { class: "money-value " + cls }, rest.join(" ")));
}

function list(a: Acct, since: number): HTMLElement[] {
  const out = [h("span", { class: "money-row chip-head", title: [a.label, a.read_at].filter(Boolean).join(" · ") },
    identity(a), " ", h("span", { class: "money-age" }, ageWords(a, since)))];
  if (a.problem) out.push(h("span", { class: "money-row warn" }, a.problem));
  out.push(h("span", { class: "money-row chip-summary" }, field(a, "bp"), " ", field(a, "open"), " ", field(a, "day")));
  const pos = [a.positions_src, a.positions_read_at].filter(Boolean).join(" · ");
  if (!a.positions_read) out.push(h("span", { class: "money-row warn", title: pos }, "Positions not read here"));
  else {
    out.push(h("span", { class: "money-row", title: pos }, "Positions " + a.positions.length + " · " + ageOf(a.positions_age_s ?? a.age_s, since)));
    for (const p of a.positions) {
      const pl = typeof p.pl === "number" ? h("span", { class: tone(p.pl) }, signed(p.pl) + " ≈") : "–";
      out.push(h("span", { class: "money-row chip-line", title: pos }, p.symbol + " Qty " + (p.qty ?? "–") + " P&L ", pl));
    }
  }
  const own = ownWorking(a);
  const work = [a.working_src, a.working_read_at].filter(Boolean).join(" · ");
  if (a.working_read) {
    const rows = a.working ?? [];
    out.push(h("span", { class: "money-row", title: work }, "Working " + rows.length + " · " + ageOf(a.working_age_s ?? a.age_s, since)));
    for (const o of rows) {
      const at = typeof o.price === "number" ? "Price " + price(o.price) : o.kind;
      out.push(h("span", { class: "money-row chip-line", title: work }, `${o.symbol} ${o.side} Qty ${o.qty ?? "–"} ${at} ${o.status}`));
    }
  } else if (own !== null) {
    out.push(h("span", { class: "money-row", title: a.orders?.src }, "Program working orders: " + own + " ", hint(OWN_ONLY, "this program's orders")));
  } else out.push(h("span", { class: "money-row warn", title: work }, "Working orders not read here"));
  if (a.view && a.broker !== "Moomoo") out.push(h("a", { href: a.view, "data-nav": "1", class: "money-row", title: viewTitle(a) }, a.broker === "Kalshi" ? "Kalshi page" : "Open ticket"));
  return out;
}

/** A chip's hover: read and its age, stale past 90 s, or not read. */
export function chipTitle(a: Acct, since_s: number): string {
  if (!a.read || typeof a.age_s !== "number") return `${a.label} · not read`;
  return `${a.label} · ${isOld(a, since_s) ? "stale, read" : "read"} ${ageOf(a.age_s, since_s)}`;
}

function chip(initial: Acct, since: () => number) {
  let account = initial;
  const btn = h("button", { type: "button", class: "acct-chip", "data-key": initial.key });
  const popup = moneyPopup(btn, "Account details", () => list(account, since()), true);
  const update = (a: Acct, boundary: boolean) => {
    account = a;
    popup.wrap.classList.toggle("chip-boundary", boundary);
    btn.classList.toggle("stale", isOld(a, since()));
    const fields = chipFields(shownNow(), a.key).map(f => field(a, f));
    const children = [identity(a), ...fields];
    children.forEach((next, i) => {
      const old = btn.children[i];
      if (!old) btn.append(i ? " " : "", next);
      else if (!old.isEqualNode(next)) old.replaceWith(next);
    });
    while (btn.children.length > children.length) {
      btn.lastElementChild!.previousSibling?.remove();
      btn.lastElementChild!.remove();
    }
    btn.title = [chipTitle(a, since()), a.read_at, ...fields.map(x => x.title)].filter(Boolean).join(" · ");
    btn.setAttribute("aria-label", [chipName(a), ...fields.map(x => x.textContent), ageWords(a, since())].join(" "));
    btn.setAttribute("aria-description", btn.title);
    popup.update();
  };
  return { ...popup, update };
}

/** One button per key. A refresh leaves the scrolling header and its open panel mounted. */
export function accountChips(): HTMLElement {
  const el = h("span", { class: "acct-chips", "aria-label": "Accounts" });
  const chips = new Map<string, ReturnType<typeof chip>>();
  let accts: Acct[] = [];
  let at = Date.now();
  const since = () => (Date.now() - at) / 1000;
  const draw = () => {
    if (document.hidden) return;
    const ordered = chipOrder(shownNow(), accts).filter(a => !a.hidden);
    const keys = new Set(ordered.map(a => a.key));
    const top = el.scrollTop;
    for (const [key, entry] of chips) {
      if (keys.has(key)) continue;
      entry.close();
      entry.wrap.remove();
      chips.delete(key);
    }
    ordered.forEach((a, i) => {
      let entry = chips.get(a.key);
      if (!entry) chips.set(a.key, entry = chip(a, since));
      if (entry.wrap !== el.children[i]) el.insertBefore(entry.wrap, el.children[i] ?? null);
      entry.update(a, i > 0 && ordered[i - 1].live !== a.live);
    });
    el.scrollTop = top;
  };
  const detach = () => {
    offA();
    offS();
    for (const entry of chips.values()) entry.close();
  };
  let started = false;
  const offA = onAccounts((list, t) => {
    if (started && !el.isConnected) return detach();
    started = true;
    accts = list;
    at = t;
    draw();
  }, () => el.isConnected ? draw() : detach());
  const offS = onShown(() => el.isConnected ? draw() : detach());
  return el;
}
