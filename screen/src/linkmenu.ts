import { h } from "./ui";
import { AREA_LINKS, type AreaLink } from "./layouts";
import { LINK_COLOR, LINK_NAME, symbolParam } from "./windows";

/** The dot of a panel: dashed follows the main chart, a colour follows its group. */
export function paintLinkDot(sq: HTMLElement, lk: AreaLink) {
  sq.className = `ld-sq${lk === "none" ? " none" : ""}${lk === "desk" ? " desk" : ""}`;
  sq.style.background = lk === "desk" ? "transparent" : LINK_COLOR[lk];
  sq.title = lk === "desk" ? "Desk: follows the workspace's symbol" : lk === "none" ? "Not linked" : `Link ${lk}`;
}

export interface LinkChip {
  el: HTMLButtonElement;
  dot: HTMLElement;
  badge: HTMLElement;
}

export function linkChip(name: string, press: (e: Event) => void): LinkChip {
  const dot = h("span", { class: "ld-sq", "aria-hidden": "true" });
  const badge = h("span", { class: "wp-symlock-badge", hidden: true });
  const el = h(
    "button",
    {
      type: "button",
      class: "mini wp-link-chip",
      "aria-haspopup": "menu",
      "aria-label": `${name}: link color group & symbol lock`,
      "data-name": "Link or lock",
      onclick: press,
    },
    dot,
    badge,
  ) as HTMLButtonElement;
  return { el, dot, badge };
}

/** `named`: the panel's title says the symbol, so the lock need not. */
export function paintLinkChip(c: LinkChip, lk: AreaLink, lock: string | null, named = false) {
  paintLinkDot(c.dot, lk);
  const word = lk === "desk" ? "Desk" : lk === "none" ? "Unlinked" : `${LINK_NAME[lk]} (${lk})`;
  c.badge.hidden = !lock;
  c.badge.textContent = !lock ? "" : named ? "🔒" : `🔒 ${lock}`;
  c.el.classList.toggle("is-sym-locked", Boolean(lock));
  c.el.title = lock
    ? `Pinned to ${lock} (group: ${word}). Click to change color dot or unlock symbol.`
    : `Sync group: ${word}. Click to pick a color dot or lock to a symbol.`;
}

/** The dot's menu, not yet placed: a colour to follow, or one symbol to stay on. */
export function linkMenu(o: { link: AreaLink; lock: string | null; symbol: string; onLink(k: AreaLink): void; onLock(symbol: string | null): void }): HTMLElement {
  const symIn = h("input", {
    type: "text",
    class: "wp-symlock-in",
    placeholder: o.symbol || "SYMBOL",
    value: o.lock ?? "",
    "aria-label": "Lock panel to symbol",
  }) as HTMLInputElement;
  const lockButton = (words: string, to: string | null, on = false) => h("button", { type: "button", class: `mini${on ? " on" : ""}`, onclick: () => o.onLock(to) }, words);
  return h(
    "div",
    { class: "wp-pop wp-link-pop", role: "menu" },
    h("span", { class: "label" }, "Sync color dot"),
    h(
      "div",
      { class: "wp-link-dots" },
      ...AREA_LINKS.map((k) =>
        h(
          "button",
          {
            type: "button",
            class: `mini wp-link-dot-btn${o.link === k ? " on" : ""}`,
            role: "menuitemradio",
            "aria-checked": String(o.link === k),
            onclick: () => o.onLink(k),
          },
          h("span", { class: `ld-sq${k === "none" ? " none" : ""}${k === "desk" ? " desk" : ""}`, style: k === "desk" ? "" : `background:${LINK_COLOR[k]}`, "aria-hidden": "true" }),
          h("span", {}, k === "desk" ? "Desk" : LINK_NAME[k]),
        ),
      ),
    ),
    h(
      "div",
      { class: "wp-symlock-sec" },
      h("span", { class: "label" }, "Symbol lock"),
      o.lock ? lockButton(`🔓 Unlock ${o.lock}`, null, true) : o.symbol ? lockButton(`🔒 Lock to ${o.symbol}`, o.symbol) : null,
      h(
        "form",
        {
          class: "wp-symlock-form",
          onsubmit: (e: Event) => {
            e.preventDefault();
            const clean = symbolParam(symIn.value);
            if (clean) o.onLock(clean);
          },
        },
        symIn,
        h("button", { type: "submit", class: "mini" }, "Lock"),
      ),
    ),
  );
}
