import { get, post } from "./api";
import { clear, h } from "./ui";

export interface PinRect {
  x: number;
  y: number;
  w: number;
  h: number;
  vw: number;
  vh: number;
  clipped: boolean;
  clip_edges: string[];
}

export interface SavedPin {
  id: number;
  created_at: string;
  kind: "bug" | "idea";
  note: string;
  page: string;
  symbol?: string | null;
  element_label: string;
  selector: string;
  rect: PinRect;
  context: Record<string, unknown>;
  resolved: boolean;
}

const MAX_ERRORS = 12;
const recentErrors: { at: string; msg: string }[] = [];
let errorHooked = false;

function recordError(msg: string) {
  const clean = String(msg ?? "").trim().slice(0, 400);
  if (!clean) return;
  recentErrors.push({ at: new Date().toISOString(), msg: clean });
  if (recentErrors.length > MAX_ERRORS) recentErrors.shift();
}

function installErrorCapture() {
  if (errorHooked || typeof window === "undefined") return;
  errorHooked = true;
  const origErr = console.error?.bind(console);
  if (origErr) {
    console.error = (...args: unknown[]) => {
      try {
        recordError(args.map((a) => (a instanceof Error ? a.message : typeof a === "string" ? a : JSON.stringify(a))).join(" "));
      } catch {
        // ignore serialization error
      }
      origErr(...args);
    };
  }
  window.addEventListener("error", (ev) => {
    recordError(ev.message || "window error");
  });
  window.addEventListener("unhandledrejection", (ev) => {
    const r = ev.reason;
    recordError(r instanceof Error ? r.message : String(r ?? "unhandled rejection"));
  });
}

/** Build a short readable CSS selector path for an element (max 4 levels). */
export function cssPathOf(el: Element): string {
  const parts: string[] = [];
  let cur: Element | null = el;
  while (cur && cur !== document.body && cur !== document.documentElement && parts.length < 4) {
    const tag = cur.tagName.toLowerCase();
    const id = cur.id ? `#${cur.id}` : "";
    const cls = [...cur.classList]
      .filter((c) => c && !c.startsWith("devpin-"))
      .slice(0, 2)
      .map((c) => `.${c}`)
      .join("");
    parts.unshift(`${tag}${id}${cls}`);
    if (id) break;
    cur = cur.parentElement;
  }
  return parts.join(" > ") || el.tagName.toLowerCase();
}

/** Human-readable label for a widget or element in JZ Terminal. */
export function describeElement(el: Element): string {
  const panel = el.closest(".wpanel, .hod-card, .dt-tile, .panel");
  const panelHead = panel?.querySelector(".wp-strip h2, .hod-card-title, .dt-sym, h2, h3")?.textContent?.trim();
  const aria = el.getAttribute("aria-label")?.trim();
  const txt = (el.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 40);
  const tag = el.tagName.toLowerCase();
  if (tag === "button" || tag === "a") {
    const name = aria || txt || tag;
    return panelHead ? `${panelHead} · ${tag}: ${name}` : `${tag}: ${name}`;
  }
  if (panelHead) {
    const sub = aria || (txt && txt !== panelHead ? txt.slice(0, 28) : "");
    return sub ? `${panelHead} · ${sub}` : panelHead;
  }
  return aria || (txt ? `${tag}: ${txt}` : cssPathOf(el));
}

/** Check if an element's rect is clipped by the viewport or an overflow ancestor. */
export function detectClipping(el: Element): PinRect {
  const r = el.getBoundingClientRect();
  const vw = window.innerWidth || 0;
  const vh = window.innerHeight || 0;
  const edges: string[] = [];
  if (r.top < 0) edges.push("viewport-top");
  if (r.left < 0) edges.push("viewport-left");
  if (vw > 0 && r.right > vw + 1) edges.push("viewport-right");
  if (vh > 0 && r.bottom > vh + 1) edges.push("viewport-bottom");

  let p = el.parentElement;
  let hops = 0;
  while (p && p !== document.body && hops < 6) {
    hops++;
    const cs = typeof getComputedStyle === "function" ? getComputedStyle(p) : null;
    if (cs && (cs.overflow === "hidden" || cs.overflowY === "hidden" || cs.overflowX === "hidden" || cs.overflow === "clip")) {
      const pr = p.getBoundingClientRect();
      if (pr.width > 0 && pr.height > 0) {
        if (r.top < pr.top - 1) edges.push("parent-top");
        if (r.left < pr.left - 1) edges.push("parent-left");
        if (r.right > pr.right + 1) edges.push("parent-right");
        if (r.bottom > pr.bottom + 1) edges.push("parent-bottom");
      }
    }
    p = p.parentElement;
  }
  return {
    x: Math.round(r.left),
    y: Math.round(r.top),
    w: Math.round(r.width),
    h: Math.round(r.height),
    vw,
    vh,
    clipped: edges.length > 0,
    clip_edges: [...new Set(edges)],
  };
}

function guessSymbol(el: Element): string | null {
  const near = el.closest("[data-symbol]")?.getAttribute("data-symbol");
  if (near && /^[A-Z0-9.-]{1,12}$/.test(near)) return near;
  const urlSym = new URLSearchParams(location.search).get("symbol")?.trim().toUpperCase();
  if (urlSym && /^[A-Z0-9.-]{1,12}$/.test(urlSym)) return urlSym;
  const panel = el.closest(".wpanel, .dt-tile, .hod-card");
  const symText = panel?.querySelector(".sym, .cv-sym input, .dt-sym")?.textContent?.trim().toUpperCase();
  if (symText && /^[A-Z]{1,6}$/.test(symText)) return symText;
  return null;
}

function captureContext(el: Element, rect: PinRect): Record<string, unknown> {
  const parent = el.parentElement;
  const pr = parent?.getBoundingClientRect();
  return {
    tag: el.tagName.toLowerCase(),
    classes: [...el.classList].slice(0, 8),
    text_snippet: (el.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 180),
    parent_selector: parent ? cssPathOf(parent) : null,
    parent_rect: pr ? { x: Math.round(pr.left), y: Math.round(pr.top), w: Math.round(pr.width), h: Math.round(pr.height) } : null,
    window_mode: document.getElementById("app")?.className ?? "",
    clipped: rect.clipped,
    clip_edges: rect.clip_edges,
    recent_errors: recentErrors.slice(-6),
  };
}

export interface DevPinHandle {
  unmount: () => void;
  startPicking: () => void;
}

let activeMount: DevPinHandle | null = null;

/** Mount the unobtrusive corner Point & Tell pin button once on document.body. */
export function mountDevPin(host: HTMLElement = document.body): DevPinHandle {
  if (activeMount && host === document.body) return activeMount;
  installErrorCapture();

  let picking = false;
  let drawerOpen = false;
  let draftEl: Element | null = null;
  let draftKind: "bug" | "idea" = "bug";
  let pins: SavedPin[] = [];
  let statusMsg = "";

  const root = h("div", { class: "devpin-root", "data-devpin-ui": "1" });
  const highlight = h("div", { class: "devpin-hl", "data-devpin-ui": "1", hidden: true });
  const tip = h("div", { class: "devpin-tip", "data-devpin-ui": "1", hidden: true });
  const banner = h("div", { class: "devpin-banner", "data-devpin-ui": "1", hidden: true }, "Click anything on screen to pin it · Esc to cancel");
  const panel = h("div", { class: "devpin-pop", "data-devpin-ui": "1", hidden: true });

  const pickBtn = h(
    "button",
    {
      type: "button",
      class: "devpin-fab",
      title: "Point & Tell: click any element on screen to pin a bug or feature idea",
      "aria-label": "Point and Tell pin tool",
      onclick: () => (picking ? stopPicking() : startPicking()),
    },
    "⌖ Pin",
  ) as HTMLButtonElement;

  const listBtn = h(
    "button",
    {
      type: "button",
      class: "devpin-count",
      title: "View saved pins",
      onclick: () => {
        if (picking) stopPicking();
        draftEl = null;
        drawerOpen = !drawerOpen;
        if (drawerOpen) void loadPins();
        renderPanel();
      },
    },
    "0",
  ) as HTMLButtonElement;

  const dock = h("div", { class: "devpin-dock", "data-devpin-ui": "1" }, pickBtn, listBtn);
  root.append(highlight, tip, banner, panel, dock);
  host.append(root);

  function updateCount() {
    const open = pins.filter((p) => !p.resolved).length;
    listBtn.textContent = String(open);
    listBtn.classList.toggle("has", open > 0);
  }

  async function loadPins() {
    const r = await get("/api/dev/pins?limit=40");
    if (r.status === 200 && Array.isArray(r.data?.pins)) {
      pins = r.data.pins;
      updateCount();
      if (drawerOpen) renderPanel();
    }
  }

  function isOwn(target: EventTarget | null): boolean {
    return target instanceof Element && Boolean(target.closest("[data-devpin-ui]"));
  }

  function onMove(ev: PointerEvent) {
    if (!picking) return;
    const tgt = document.elementFromPoint(ev.clientX, ev.clientY);
    if (!tgt || isOwn(tgt)) {
      highlight.hidden = true;
      tip.hidden = true;
      return;
    }
    const r = tgt.getBoundingClientRect();
    highlight.hidden = false;
    highlight.style.left = `${r.left}px`;
    highlight.style.top = `${r.top}px`;
    highlight.style.width = `${r.width}px`;
    highlight.style.height = `${r.height}px`;

    const rect = detectClipping(tgt);
    tip.hidden = false;
    tip.textContent = `${describeElement(tgt)} (${rect.w}×${rect.h}${rect.clipped ? " · CLIPPED" : ""})`;
    tip.style.left = `${Math.max(8, Math.min(window.innerWidth - 280, r.left))}px`;
    tip.style.top = `${Math.max(8, r.top > 34 ? r.top - 28 : r.bottom + 6)}px`;
  }

  function onClickCapture(ev: MouseEvent) {
    if (!picking) return;
    if (isOwn(ev.target)) return;
    ev.preventDefault();
    ev.stopPropagation();
    ev.stopImmediatePropagation();
    const tgt = (document.elementFromPoint(ev.clientX, ev.clientY) ?? ev.target) as Element | null;
    stopPicking();
    if (!tgt || isOwn(tgt)) return;
    draftEl = tgt;
    drawerOpen = false;
    statusMsg = "";
    renderPanel();
  }

  function onKey(ev: KeyboardEvent) {
    if (ev.key === "Escape") {
      if (picking) {
        ev.preventDefault();
        stopPicking();
      } else if (draftEl || drawerOpen) {
        draftEl = null;
        drawerOpen = false;
        renderPanel();
      }
    }
  }

  function startPicking() {
    picking = true;
    draftEl = null;
    drawerOpen = false;
    pickBtn.classList.add("on");
    banner.hidden = false;
    panel.hidden = true;
    window.addEventListener("pointermove", onMove, true);
    window.addEventListener("click", onClickCapture, true);
    window.addEventListener("keydown", onKey, true);
  }

  function stopPicking() {
    picking = false;
    pickBtn.classList.remove("on");
    banner.hidden = true;
    highlight.hidden = true;
    tip.hidden = true;
    window.removeEventListener("pointermove", onMove, true);
    window.removeEventListener("click", onClickCapture, true);
    if (!draftEl && !drawerOpen) window.removeEventListener("keydown", onKey, true);
  }

  function renderPanel() {
    if (!draftEl && !drawerOpen) {
      panel.hidden = true;
      clear(panel);
      return;
    }
    panel.hidden = false;
    window.addEventListener("keydown", onKey, true);

    if (draftEl) {
      const target = draftEl;
      const rect = detectClipping(target);
      const label = describeElement(target);
      const selector = cssPathOf(target);
      const sym = guessSymbol(target);
      const page = `${location.pathname}${location.search}`;
      const ta = h("textarea", {
        class: "devpin-ta",
        rows: "3",
        placeholder: "What's wrong or what feature would you like here?",
      }) as HTMLTextAreaElement;

      const save = async () => {
        const note = ta.value.trim();
        if (!note) {
          statusMsg = "Type a short note first.";
          renderPanel();
          return;
        }
        const freshRect = detectClipping(target);
        const r = await post("/api/dev/pins", {
          kind: draftKind,
          note,
          page,
          symbol: sym,
          element_label: label,
          selector,
          rect: freshRect,
          context: captureContext(target, freshRect),
        });
        if (r.status === 200 && r.data?.pin) {
          const saved: SavedPin = r.data.pin;
          pins = [saved, ...pins];
          updateCount();
          try {
            await navigator.clipboard?.writeText(`Pin #${saved.id}: ${saved.note}`);
          } catch {
            // clipboard optional
          }
          draftEl = null;
          drawerOpen = true;
          statusMsg = `Saved Pin #${saved.id} (copied)`;
          renderPanel();
        } else {
          statusMsg = r.data?.error ?? "Could not save pin.";
          renderPanel();
        }
      };

      ta.addEventListener("keydown", (e) => {
        if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
          e.preventDefault();
          void save();
        }
      });

      clear(
        panel,
        h(
          "div",
          { class: "devpin-head" },
          h("strong", {}, "New Pin"),
          h(
            "span",
            { class: "seg" },
            h("button", { type: "button", class: `mini${draftKind === "bug" ? " on" : ""}`, onclick: () => { draftKind = "bug"; renderPanel(); } }, "Bug"),
            h("button", { type: "button", class: `mini${draftKind === "idea" ? " on" : ""}`, onclick: () => { draftKind = "idea"; renderPanel(); } }, "Idea"),
          ),
          h("button", { type: "button", class: "mini", onclick: () => { draftEl = null; renderPanel(); } }, "×"),
        ),
        h(
          "div",
          { class: "devpin-meta small dim" },
          h("div", {}, h("strong", {}, label)),
          h("div", {}, `${page}${sym ? ` · ${sym}` : ""} · ${rect.w}×${rect.h}${rect.clipped ? " · CLIPPED" : ""}`),
        ),
        ta,
        statusMsg ? h("div", { class: "small warn" }, statusMsg) : null,
        h(
          "div",
          { class: "devpin-foot" },
          h("button", { type: "button", class: "mini", onclick: () => startPicking() }, "Re-pick"),
          h("button", { type: "button", class: "mini on", onclick: () => void save() }, "Save Pin"),
        ),
      );
      setTimeout(() => ta.focus(), 0);
      return;
    }

    // Saved pins drawer
    const openPins = pins.filter((p) => !p.resolved);
    clear(
      panel,
      h(
        "div",
        { class: "devpin-head" },
        h("strong", {}, `Saved Pins (${openPins.length})`),
        h("button", { type: "button", class: "mini on", onclick: () => startPicking() }, "+ New Pin"),
        h("button", { type: "button", class: "mini", onclick: () => { drawerOpen = false; renderPanel(); } }, "×"),
      ),
      statusMsg ? h("div", { class: "small up", style: "margin-bottom:6px" }, statusMsg) : null,
      openPins.length
        ? h(
            "div",
            { class: "devpin-list" },
            ...openPins.map((p) =>
              h(
                "div",
                { class: "devpin-item" },
                h(
                  "div",
                  { class: "devpin-item-top" },
                  h("span", { class: `hod-pill ${p.kind === "idea" ? "p-cyan" : "p-danger"}` }, `#${p.id} ${p.kind}`),
                  h("strong", { class: "small" }, p.element_label),
                ),
                h("div", { class: "small devpin-note" }, p.note),
                h(
                  "div",
                  { class: "devpin-item-actions" },
                  h("span", { class: "dim small" }, `${p.page}${p.symbol ? ` · ${p.symbol}` : ""}`),
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mini",
                      onclick: () => {
                        void navigator.clipboard?.writeText(`Fix Pin #${p.id}`);
                        statusMsg = `Copied "Fix Pin #${p.id}"`;
                        renderPanel();
                      },
                    },
                    "Copy",
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mini",
                      onclick: async () => {
                        await post(`/api/dev/pins/${p.id}/resolve`, { resolved: true });
                        pins = pins.map((x) => (x.id === p.id ? { ...x, resolved: true } : x));
                        updateCount();
                        renderPanel();
                      },
                    },
                    "Done",
                  ),
                  h(
                    "button",
                    {
                      type: "button",
                      class: "mini",
                      onclick: async () => {
                        await post(`/api/dev/pins/${p.id}/delete`, {});
                        pins = pins.filter((x) => x.id !== p.id);
                        updateCount();
                        renderPanel();
                      },
                    },
                    "×",
                  ),
                ),
              ),
            ),
          )
        : h("div", { class: "dim small", style: "padding:10px 0" }, "No open pins. Click ⌖ Pin and point at anything on screen."),
    );
  }

  void loadPins();

  const handle: DevPinHandle = {
    startPicking,
    unmount: () => {
      stopPicking();
      window.removeEventListener("keydown", onKey, true);
      root.remove();
      if (activeMount === handle) activeMount = null;
    },
  };
  if (host === document.body) activeMount = handle;
  return handle;
}
