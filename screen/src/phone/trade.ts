import "./trade.css";
import { getWithin, READ_MS } from "../api";
import { daytradeTile, checkTileOf, type Side, type Tile, type TileKept } from "../daytrade/tile";
import { bucketOf } from "../daytrade/buckets";
import { gateWhy, OFF_WORDS, readOff, tileHost } from "../daytrade/host";
import { listAddon } from "../nav";
import { windowId } from "../orderreq";
import { haltNote, type From } from "../haltlines";
import { clear, h, note } from "../ui";
import { SYMBOL_RE, type PhoneDo } from "./views";

const KEPT = "phone.tile";
const RECENT = "phone.symbols";
const RECENT_MAX = 12;
const AWAY = "The phone was locked or left this app: what was previewed is ended. Preview again.";
const TURN = "Turn the phone upright to order.";
const ENDED = "What was previewed and not sent is ended.";
/** How long after a read that failed, of the screen's switch or the form's own, the next one is asked for. */
const RETRY_MS = 4000;
const SIZES = ["1m", "5m", "15m", "1h", "1D"] as const;

function kept<T>(key: string, fallback: T): any | T {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null") ?? fallback;
  } catch {
    return fallback;
  }
}
function keep(key: string, v: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(v));
  } catch {
    /* a browser that keeps nothing starts afresh */
  }
}
const keptTile = (): TileKept => checkTileOf(SIZES, kept(KEPT, null));
const recent = (): string[] => {
  const v = kept(RECENT, []);
  return Array.isArray(v) ? v.filter((s) => typeof s === "string" && SYMBOL_RE.test(s)).slice(0, RECENT_MAX) : [];
};

/** The symbol tapped for the Trade tab that opens next: a browser that keeps nothing still opens this one, not the last. */
let picked = "";

/** The symbol the Trade tab opens with next. */
export function pickSymbol(symbol: string): void {
  const s = symbol.trim().toUpperCase();
  if (!SYMBOL_RE.test(s)) return;
  picked = s;
  keep(KEPT, { ...keptTile(), symbol: s });
}

/** One day-trade tile: the chart, the position, and the order form in a sheet. */
export function tradeView(root: HTMLElement, to: PhoneDo, open?: Side): () => void {
  let done = false;
  let tile: Tile | null = null;
  const tapped = picked;
  picked = "";
  let k = keptTile();
  if (tapped) k = { ...k, symbol: tapped };
  /** An order sheet asked for and not open yet: it opens for this symbol only, and only while this tab is looked at. */
  let wanted: { side: Side; symbol: string; why?: string } | null = open && tapped ? { side: open, symbol: tapped } : null;
  let timer: ReturnType<typeof setInterval> | undefined;
  let retry: ReturnType<typeof setInterval> | undefined;
  // The first read asked for last: an older one's answer is not used.
  let reads = 0;
  let reading = false;
  /** Reads the switches again now, if the form's own could not be read, or with no account picked any: until then no position and no Close show, or the account is not in the list. */
  let readOwn = () => {};
  const sideways = window.matchMedia?.("(orientation: landscape) and (max-height: 500px)");

  const chips = h("div", { class: "ph-chips" });
  // Said only where the row of symbols is out of view: a chart made big or the phone on its side.
  const name = h("b", { class: "ph-name" });
  const last = h("b", { class: "ph-last" });
  const pct = h("span", { class: "ph-pct" });
  const old = h("span", { class: "ph-old", hidden: true }, "OLD");
  let priced: From | null = null;
  const haltLines = haltNote({ symbol: () => tile?.symbol() ?? "", from: () => priced, shape: "pair" });
  const toolsBtn = h("button", { type: "button", class: "ph-ico", "aria-pressed": "false", onclick: () => tools(!pageEl.classList.contains("has-tools")) }, "Tools");
  const bigBtn = h("button", { type: "button", class: "ph-ico", "aria-pressed": "false", onclick: () => big(!pageEl.classList.contains("is-big")) }, "Expand");
  // Over the chart, which gives it the room: Buy, Sell and Close stay where they are.
  const says = h("p", { class: "ph-says", role: "status", hidden: true });
  const host = h("div", { class: "ph-tile" });
  const bar = h(
    "div",
    { class: "ph-bs" },
    h("button", { type: "button", class: "ph-buy", onclick: () => order("buy") }, "Buy"),
    h("button", { type: "button", class: "ph-sell", onclick: () => order("sell") }, "Sell"),
  );
  const pageEl = h("div", { class: "ph-desk" }, chips, h("div", { class: "ph-head" }, name, last, pct, old, haltLines.line, h("span", { class: "ph-gap" }), toolsBtn, bigBtn), says, host, bar);
  const waitSays = h("p", { class: "note warn", role: "status" });
  const tryBtn = h(
    "button",
    {
      type: "button",
      onclick: () => {
        tryBtn.textContent = "Reading…";
        void start();
      },
    },
    "Try again",
  );
  const waitBox = h("div", { class: "ph-wait" }, waitSays, tryBtn, h("button", { type: "button", onclick: () => to.go("/setup?tab=brokers") }, "Setup"));

  function tell(words: string) {
    says.textContent = words;
    says.hidden = !words;
  }
  /** Opens the sheet asked for, if its symbol is still the one shown. On its side the phone has no room for the form. */
  function openWanted() {
    if (!wanted || !tile) return;
    const w = wanted;
    if (sideways?.matches && tile.symbol() === w.symbol) return tell(w.why ? `${TURN} ${w.why}` : TURN);
    wanted = null;
    if (tile.symbol() === w.symbol) tile.showOrder(true, w.side, w.why);
  }
  function order(side: Side) {
    if (!tile) return;
    wanted = { side, symbol: tile.symbol() };
    openWanted();
  }

  /** What the open sheet covers is not to be reached, by a finger or a screen reader. */
  function covered(on: boolean) {
    pageEl.classList.toggle("has-sheet", on);
    // The chart alone of the tile: the sheet is in the tile too, and a form in anything inert sends nothing.
    for (const e of [bar, host.querySelector(".dt-chartwrap"), document.querySelector(".ph-nav")]) e?.toggleAttribute("inert", on);
  }
  function tools(on: boolean) {
    pageEl.classList.toggle("has-tools", on);
    toolsBtn.setAttribute("aria-pressed", String(on));
  }
  function big(on: boolean) {
    pageEl.classList.toggle("is-big", on);
    document.documentElement.classList.toggle("ph-big", on);
    bigBtn.setAttribute("aria-pressed", String(on));
    bigBtn.textContent = on ? "Shrink" : "Expand";
    tile?.setBig(on);
  }

  function show(symbol: string) {
    const s = symbol.trim().toUpperCase();
    if (!s) return;
    if (!SYMBOL_RE.test(s)) return paintChips(`${s}: a symbol is capital letters, digits, . or -.`);
    tile?.setSymbol(s);
  }
  function paintChips(why = "") {
    const list = recent();
    const now = tile?.symbol() ?? k.symbol;
    name.textContent = now;
    const box = h("input", { class: "ph-add", "aria-label": "Type a symbol", placeholder: list.length ? "+" : "Symbol", autocomplete: "off", autocapitalize: "characters", autocorrect: "off", spellcheck: "false", enterkeyhint: "go" }) as HTMLInputElement;
    box.addEventListener("keydown", (e) => {
      if (e.key !== "Enter") return;
      e.preventDefault();
      box.blur();
    });
    box.addEventListener("change", () => show(box.value));
    clear(
      chips,
      ...list.map((s) => h("button", { type: "button", "aria-pressed": String(s === now), "data-symbol": s, onclick: () => show(s) }, s)),
      box,
      why ? h("span", { class: "warn small", role: "status" }, why) : null,
    );
    chips.querySelector('[aria-pressed="true"]')?.scrollIntoView?.({ inline: "nearest", block: "nearest" });
  }
  function remember(symbol: string) {
    if (!SYMBOL_RE.test(symbol)) return;
    const list = recent();
    // One already there keeps its place: the row does not jump under a finger.
    if (!list.includes(symbol)) keep(RECENT, [symbol, ...list].slice(0, RECENT_MAX));
  }

  /** A Preview is ended with the form shown now, or its words say that one was: what takes its place says so too. */
  const ended = () => !!tile?.previewed() || !!host.textContent?.includes(ENDED);

  function off(words: string) {
    end("A Send was on its way when the screen went off: its answer shows here.");
    clear(root, note(words, "warn"), h("button", { type: "button", onclick: () => to.go("/setup?tab=brokers") }, "Setup"));
  }

  function make(h0: Awaited<ReturnType<typeof tileHost>>) {
    tile = daytradeTile({
      index: 0,
      where: `phone.${windowId()}`,
      kept: k,
      sheet: true,
      chartSizes: SIZES,
      ...h0.forTile,
      save: (t) => {
        k = t;
        keep(KEPT, t);
      },
      onSymbolChange: (s) => {
        wanted = null;
        tell("");
        remember(s);
        paintChips();
      },
      onSheet: (on, ended) => {
        covered(on);
        tell(ended ?? "");
      },
      onQuote: (q) => {
        last.textContent = q?.last == null ? "—" : q.last < 1 ? q.last.toFixed(4) : q.last.toFixed(2);
        pct.textContent = q?.pct == null ? "" : `${q.pct >= 0 ? "+" : "−"}${Math.abs(q.pct).toFixed(1)}%`;
        pct.className = `ph-pct ${(q?.pct ?? 0) >= 0 ? "up" : "down"}`;
        old.hidden = !q?.old;
        priced = q?.last && !q.old ? { at: q.last, what: "the last price" } : null;
        haltLines.update();
      },
    });
    clear(host, tile.el);
    if (k.symbol) remember(k.symbol);
    paintChips();
  }

  const onAway = () => {
    if (document.hidden) {
      wanted = null;
      tile?.drop(AWAY);
    } else if (tile) {
      tile.check();
      readOwn();
    } else void start();
  };
  const onTurn = () => {
    // On its side only the chart shows: the order sheet shuts, unless a Send is on its way.
    if (sideways?.matches) return void tile?.showOrder(false);
    tell((says.textContent ?? "").replace(TURN, "").trim());
    openWanted();
  };

  function end(words = "A Send was on its way when the page was left: its answer shows here.") {
    if (done) return;
    done = true;
    wanted = null;
    clearInterval(timer);
    clearInterval(retry);
    haltLines.dispose();
    document.removeEventListener("visibilitychange", onAway);
    window.removeEventListener("pagehide", onHide);
    sideways?.removeEventListener?.("change", onTurn);
    document.documentElement.classList.remove("ph-big");
    covered(false);
    tile?.dispose(words);
    tile = null;
  }
  const onHide = () => end();

  document.addEventListener("visibilitychange", onAway);
  window.addEventListener("pagehide", onHide);
  sideways?.addEventListener?.("change", onTurn);

  /** Not read, and not read as off: said, and read again by itself while the page is looked at. */
  function wait(why: string) {
    reading = false;
    tryBtn.textContent = "Try again";
    const words = `${why} It is read again every few seconds.`;
    if (waitSays.textContent !== words) waitSays.textContent = words;
    if (!waitBox.isConnected) clear(root, waitBox);
    retry ??= setInterval(() => {
      if (!root.isConnected) end();
      else if (!reading && !document.hidden) void start();
    }, RETRY_MS);
  }

  async function start() {
    if (done || tile) return;
    const me = ++reads;
    reading = true;
    const r = await getWithin("/api/daytrade", READ_MS);
    if (done || me !== reads) return;
    if (r.status === 404) listAddon("/daytrade", false);
    if (readOff(r)) return off(OFF_WORDS);
    const closed = gateWhy(r);
    if (closed) return wait(closed);
    const hosted = await tileHost({
      tiles: () => (tile ? [tile] : []),
      over: () => done || !root.isConnected,
      shut: () => {
        const words = ended() ? `${OFF_WORDS} What was previewed is ended: it was not sent.` : OFF_WORDS;
        // Said on the page itself: no notice as well.
        tile?.drop(words);
        off(words);
      },
      remake: (changed, notRead) => {
        if (!tile) return;
        const at = bucketOf(tile.kept().bucket);
        // Another account's switch: the form, its sheet and what it holds stay.
        if (!at || !changed.includes(at.id)) {
          tile.listAccounts();
          return tile.check();
        }
        const side = tile.side();
        const over = ended() ? ` ${ENDED}` : "";
        tile.dispose("A Send was on its way when the form was made again: its answer shows here.");
        covered(false);
        make(hosted);
        if (!side) return;
        const now = hosted.forTile.open().includes(at.id) ? `${at.name} is ${notRead.includes(at.id) ? "read as on again" : "switched on now"}` : hosted.forTile.unread().includes(at.id) ? `${at.name}'s switch could not be read` : `${at.name} is switched off now`;
        wanted = { side, symbol: k.symbol, why: `${now}: this form was made again.${over}` };
        openWanted();
      },
    });
    if (done || me !== reads) return;
    clearInterval(retry);
    clear(root, pageEl);
    make(hosted);
    openWanted();
    // One read at a time: an older answer never comes over a newer one.
    let asked = false;
    const again = () => {
      if (asked) return;
      asked = true;
      void hosted.again().finally(() => (asked = false));
    };
    readOwn = () => {
      if (!tile || document.hidden) return;
      const at = tile.kept().bucket;
      const unread = hosted.forTile.unread();
      // With no account picked, only while none can be: a slow read then never ends a Preview held on one picked since.
      if (at ? unread.includes(at) : unread.length && !hosted.forTile.open().length) again();
    };
    timer = setInterval(() => (root.isConnected ? again() : end()), 60_000);
    retry = setInterval(() => readOwn(), RETRY_MS);
  }
  clear(root, h("p", { class: "ph-wait ph-dim" }, "Reading…"));
  void start();
  return end;
}
