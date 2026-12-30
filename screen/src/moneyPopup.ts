import { clear, h } from "./ui";

let serial = 0;
let activePopup: { wrap: HTMLElement; close: () => void } | undefined;

export function closeDetachedPopup() {
  if (activePopup && !activePopup.wrap.isConnected) activePopup.close();
}

/** Fixed positioning escapes the header's scrolling chip area. Only the open panel listens. */
export function moneyPopup(btn: HTMLElement, label: string, render: (opening: boolean) => HTMLElement[], chip = false) {
  const id = "money-popup-" + ++serial;
  const list = h("div", { id, class: chip ? "money-list chip-list" : "money-list", role: "group", "aria-label": label, tabindex: -1, hidden: true });
  const wrap = h("span", { class: chip ? "money-menu chip-wrap" : "money-menu" }, btn, list);
  btn.setAttribute("aria-controls", id);
  btn.setAttribute("aria-expanded", "false");
  const position = () => {
    if (!wrap.isConnected) return close();
    const r = btn.getBoundingClientRect();
    const above = r.top - 8;
    const below = window.innerHeight - r.bottom - 8;
    const flip = above > below;
    list.style.maxHeight = Math.min(window.innerHeight * 0.7, Math.max(0, above, below)) + "px";
    const { width, height } = list.getBoundingClientRect();
    list.style.left = Math.max(8, Math.min(chip ? r.right - width : r.left, window.innerWidth - width - 8)) + "px";
    list.style.top = Math.max(8, Math.min(flip ? r.top - height : r.bottom, window.innerHeight - height - 8)) + "px";
  };
  const scroll = (e: Event) => {
    if (e.target !== list) position();
  };
  const outside = (e: Event) => {
    if (!e.composedPath().includes(wrap)) close();
  };
  const escape = (e: KeyboardEvent) => {
    if (e.key === "Escape") close(true);
  };
  const close = (focus = false) => {
    if (list.hidden) return;
    activePopup = undefined;
    list.hidden = true;
    btn.setAttribute("aria-expanded", "false");
    window.removeEventListener("resize", position);
    window.removeEventListener("scroll", scroll, true);
    document.removeEventListener("click", outside);
    document.removeEventListener("keydown", escape);
    clear(list);
    if (focus) btn.focus();
  };
  const choices = () => [...list.querySelectorAll<HTMLElement>("button, a")].filter(x => !x.closest("[hidden]"));
  const update = (opening = false) => {
    if (!opening && list.hidden) return;
    const active = document.activeElement as HTMLElement | null;
    const restore = active && list.contains(active) && active !== list;
    const top = list.scrollTop;
    const rows = render(opening);
    if (!rows.length) return close();
    // Keep focused links and help buttons mounted during a detail refresh.
    if (chip && !opening) {
      for (const [i, row] of rows.entries()) {
        const old = list.children[i];
        if (!old) list.append(row);
        else if (!old.isEqualNode(row)) {
          const help = old.querySelector(".hint");
          if (help && row.querySelector(".hint")) {
            old.firstChild!.textContent = row.firstChild!.textContent;
            (old as HTMLElement).title = row.title;
          } else old.replaceWith(row);
        }
      }
      while (list.children.length > rows.length) list.lastElementChild!.remove();
    } else clear(list, ...rows);
    list.hidden = false;
    position();
    if (opening) {
      list.scrollTop = 0;
      const selected = list.querySelector<HTMLElement>('[aria-checked="true"]');
      const target = selected ?? list;
      target.focus({ preventScroll: true });
      selected?.scrollIntoView?.({ block: "nearest" });
    } else {
      if (restore && !active.isConnected) {
        const choice = active.dataset.choice;
        const match = choice === undefined ? null : choices().find(x => x.dataset.choice === choice && x.tagName === active.tagName);
        (match ?? list).focus({ preventScroll: true });
      }
      list.scrollTop = top;
    }
  };
  btn.addEventListener("click", () => {
    if (!list.hidden) return close(true);
    if (btn.getAttribute("aria-disabled") === "true") return;
    activePopup?.close();
    update(true);
    if (list.hidden) return;
    activePopup = { wrap, close };
    btn.setAttribute("aria-expanded", "true");
    window.addEventListener("resize", position);
    window.addEventListener("scroll", scroll, true);
    document.addEventListener("click", outside);
    document.addEventListener("keydown", escape);
  });
  list.addEventListener("click", e => {
    const target = e.target as Element;
    if (target.closest("a")) close();
  });
  wrap.addEventListener("keydown", e => {
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    if (chip) return;
    const opening = list.hidden;
    if (opening) btn.click();
    const items = choices();
    if (!items.length) return;
    e.preventDefault();
    if (opening && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      items[e.key === "ArrowDown" ? 0 : items.length - 1].focus();
      return;
    }
    const i = items.indexOf(document.activeElement as HTMLElement);
    const n = items.length;
    const next = e.key === "Home" ? 0 : e.key === "End" ? n - 1 :
      e.key === "ArrowUp" ? (i < 0 ? n - 1 : (i - 1 + n) % n) : (i + 1) % n;
    items[next].focus();
  });
  return { wrap, list, close, update, position };
}
