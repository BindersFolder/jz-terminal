import { h, clear } from "../ui";
import type { PanelType } from "../layouts";
import { getActiveBroker } from "../activeBroker";
import { askjPanel, booksPanel, chartPanel, deskPoll, newsPanel, ordersPanel, watchPanel, wpanel } from "./workspace";
import { level2Panel } from "../panels/level2";
import { quickTradePanel } from "../panels/quicktrade";
import { breakingSwitch } from "../breaking";
import { tickerSwitch } from "../ticker";
import {
  DOCK_BUS,
  DOCK_COMMIT_MS,
  DOCK_MISSING_ORIGIN_WORDS,
  DOCK_NO_LOCKS_WORDS,
  DOCK_TTL_MS,
  bus,
  chartParams,
  chartStateOf,
  consumeDockOrigin,
  hasDockLocks,
  lastLinkSymbol,
  linkControl,
  linkParam,
  openHead,
  openWindow,
  params,
  randomDockId,
  setParams,
  setTitle,
  symbolParam,
  withParams,
  type Link,
  type LinkControl,
  type PanelKey,
} from "../windows";

export const DEFAULT_LINK: Record<PanelKey, Link> = { chart: "none", watchlists: "1", books: "none", orders: "1", news: "1", askj: "none", level2: "1", trade: "1" };

const PANEL_TYPE_OF: Record<PanelKey, PanelType> = {
  chart: "chart",
  watchlists: "watchlist",
  books: "books",
  orders: "orders",
  news: "news",
  askj: "askj",
  level2: "level2",
  trade: "trade",
};

export async function singlePanel(
  root: HTMLElement,
  key: PanelKey,
  extra: HTMLElement,
  opts?: { originWorkspaceId?: string },
) {
  const requesterId = randomDockId();
  const dockOpId = randomDockId();
  let dockSeq = 0;
  const originWorkspaceId = opts?.originWorkspaceId ?? consumeDockOrigin(location.pathname + location.search);
  if (originWorkspaceId) {
    const prev = history.state && typeof history.state === "object" ? (history.state as Record<string, unknown>) : {};
    if (prev.dockOrigin !== originWorkspaceId) {
      history.replaceState({ ...prev, dockOrigin: originWorkspaceId }, "", location.pathname + location.search);
    }
  }
  const q = params();
  let lockedSym: string | null = symbolParam(q.get("symlock"));
  const write = (c: Record<string, string | null>) => root.isConnected && setParams(c);
  const linkFor = (onSymbol: (s: string) => void, getCurrentSym?: () => string) => {
    const l = linkControl({
      initial: linkParam(q.get("link"), DEFAULT_LINK[key]),
      onSymbol: (s) => {
        if (!lockedSym) onSymbol(s);
      },
      onChange: (v) => write({ link: v }),
      ...(getCurrentSym
        ? {
            symbolLock: {
              get: () => lockedSym,
              current: getCurrentSym,
              set: (sym) => {
                lockedSym = sym;
                write({ symlock: sym });
                if (sym) onSymbol(sym);
              },
            },
          }
        : {}),
    });
    (openHead()?.link ?? extra).append(l.wrap);
    write({ link: l.link() });
    return l;
  };

  let activeDockOff: (() => void) | null = null;
  let activeDockTimer: ReturnType<typeof setTimeout> | null = null;
  let pendingDock: { id: string; opId: string; seq: number; target: string; sentAt: number; deadlineAt: number } | null = null;
  const clearDockWait = () => {
    pendingDock = null;
    activeDockOff?.();
    activeDockOff = null;
    if (activeDockTimer !== null) clearTimeout(activeDockTimer);
    activeDockTimer = null;
  };

  const dockSay = h("span", { class: "dock-say small", role: "status", "aria-live": "polite" });
  function addDockBack(opts: { link: () => string; state: () => Record<string, unknown>; mayDock?: () => string | null }) {
    const locksOk = hasDockLocks();
    if (!locksOk) clear(dockSay, DOCK_NO_LOCKS_WORDS);
    const btn: HTMLButtonElement = h(
      "button",
      {
        type: "button",
        class: "mini dock-back",
        disabled: !locksOk,
        title: locksOk ? "Dock this panel back into the F1 workspace" : DOCK_NO_LOCKS_WORDS,
        onclick: () => {
          if (!hasDockLocks()) {
            btn.disabled = true;
            btn.title = DOCK_NO_LOCKS_WORDS;
            return clear(dockSay, DOCK_NO_LOCKS_WORDS);
          }
          const blocked = opts.mayDock?.();
          if (blocked) return clear(dockSay, blocked);
          clearDockWait();
          clear(dockSay);
          if (!originWorkspaceId) {
            return clear(dockSay, DOCK_MISSING_ORIGIN_WORDS);
          }
          const id = dockOpId;
          const opId = dockOpId;
          const seq = ++dockSeq;
          const sentAt = Date.now();
          const deadlineAt = sentAt + DOCK_TTL_MS;
          const target = originWorkspaceId;
          pendingDock = { id, opId, seq, target, sentAt, deadlineAt };
          const ch = bus(DOCK_BUS);
          activeDockOff = ch.on((m) => {
            if (!pendingDock || !m || m.type !== "dock-ack") return;
            if (m.id !== pendingDock.id || m.to !== requesterId) return;
            if (m.opId !== undefined && m.opId !== pendingDock.opId) return;
            if (m.seq !== undefined && m.seq !== pendingDock.seq) return;
            if (typeof m.workspaceId !== "string" || m.workspaceId !== pendingDock.target) return;
            if (typeof m.ts !== "number" || !Number.isFinite(m.ts)) return;
            const now = Date.now();
            if (now >= pendingDock.deadlineAt || m.ts >= pendingDock.deadlineAt || m.ts < pendingDock.sentAt - DOCK_TTL_MS) return;
            // Requester listens until sentAt + DOCK_TTL_MS (2000 ms), 500 ms past workspace's 1500 ms commit cutoff.
            clearDockWait();
            if (m.ok === true) {
              window.close();
            } else {
              clear(dockSay, String(m.reason || DOCK_MISSING_ORIGIN_WORDS));
            }
          });
          activeDockTimer = setTimeout(() => {
            if (typeof document === "undefined") return;
            clearDockWait();
            clear(dockSay, DOCK_MISSING_ORIGIN_WORDS);
          }, DOCK_TTL_MS);
          ch.post({
            type: "dock-back",
            id,
            opId,
            seq,
            from: requesterId,
            target,
            ts: sentAt,
            ttl: DOCK_TTL_MS,
            commitTtl: DOCK_COMMIT_MS,
            panel: PANEL_TYPE_OF[key],
            link: opts.link(),
            state: opts.state(),
          });
        },
      },
      "Dock back",
    ) as HTMLButtonElement;
    extra.append(dockSay);
    const head = openHead();
    head ? head.more(btn) : extra.append(btn);
  }

  const leave = (stop: () => void) => {
    const t = setInterval(() => {
      if (typeof document === "undefined") return clearInterval(t);
      if (root.isConnected) return;
      clearInterval(t);
      clearDockWait();
      stop();
    }, 1000);
  };

  if (key === "chart") {
    const initLink = linkParam(q.get("link"), DEFAULT_LINK.chart);
    const linkedSym = initLink !== "none" ? lastLinkSymbol(initLink) : null;
    const symbol = lockedSym ?? symbolParam(q.get("symbol")) ?? linkedSym ?? symbolParam(localStorage.getItem("ws.symbol")) ?? "SPY";
    const title = (s: string, size: string) => setTitle(`${s} ${size} · Chart`);
    let link!: LinkControl;
    const chart = await chartPanel({
      symbol,
      state: chartStateOf(q),
      kindOf: () => "",
      onNews: (s) => openWindow(withParams("/w/news", "", { symbol: s })),
      onState: (sym, s) => {
        write({ symbol: sym, ...chartParams(s) });
        title(sym, s.size);
      },
      symbolBox: (s) => {
        void chart.show(s);
        if (!lockedSym) link.share(s);
      },
      ownPoll: true,
      dayLine: true,
    });
    link = linkFor((s) => void chart.show(s), () => chart.symbol());
    addDockBack({
      link: () => link.link(),
      state: () => {
        const s = chart.state();
        return {
          symbol: chart.symbol(),
          range: s.range,
          size: s.size,
          type: s.type,
          inds: [...s.inds],
          ext: s.ext,
          ...(s.settings ? { settings: s.settings } : {}),
          ...(lockedSym ? { symLock: lockedSym } : {}),
        };
      },
      mayDock: () => (chart.boxOpen() ? "An order box is open: close it first." : null),
    });
    clear(root, chart.el);
    leave(() => (link.stop(), chart.stop()));
    await chart.show(symbol);
    return;
  }

  if (key === "watchlists") {
    let shown = "";
    const listQ = Number(q.get("list") ?? NaN);
    const watch = watchPanel({
      list: Number.isInteger(listQ) && listQ > 0 ? listQ : null,
      symbol: () => shown,
      pick: (s) => {
        shown = s;
        watch.redraw();
        link.share(s);
      },
      onList: (id) => write({ list: String(id) }),
    });
    const link = linkFor((s) => {
      shown = s;
      watch.redraw();
    });
    addDockBack({
      link: () => link.link(),
      state: () => (watch.listId() ? { list: watch.listId() } : {}),
    });
    setTitle("Watchlist");
    clear(root, watch.el);
    leave(() => (link.stop(), watch.stop()));
    await watch.ready;
    return;
  }

  if (key === "books" || key === "orders") {
    const link = key === "orders" ? linkFor(() => {}) : null;
    const panel = key === "books" ? booksPanel() : ordersPanel((s) => link?.share(s));
    const poll = deskPoll(
      root,
      (d) => panel.set(d),
      () => ({ bots: key === "books", ibkr: key === "books" || getActiveBroker() === "ibkr" }),
    );
    addDockBack({
      link: () => (link ? link.link() : "desk"),
      state: () => ({}),
    });
    setTitle(key === "books" ? "Books" : "Orders and positions");
    openHead()?.more(h("span", { class: "dim" }, "Refresh", poll.fresh));
    clear(root, poll.head, panel.el);
    leave(() => (link?.stop(), poll.stop()));
    await poll.ready;
    return;
  }

  if (key === "news") {
    const initLink = linkParam(q.get("link"), DEFAULT_LINK.news);
    const initSym = lockedSym ?? symbolParam(q.get("symbol")) ?? (initLink !== "none" ? lastLinkSymbol(initLink) : null);
    const named = (s: string | null) => setTitle(s ? `${s} · News` : "News");
    const n = newsPanel({
      filter: q.get("filter"),
      symbol: initSym,
      onState: (s) => {
        write({ filter: s.filter, symbol: s.symbol });
        named(s.symbol);
      },
    });
    const link = linkFor((s) => n.news.setSymbol(s), () => n.news.state().symbol ?? "");
    addDockBack({
      link: () => link.link(),
      state: () => ({ ...n.news.state(), ...(lockedSym ? { symLock: lockedSym } : {}) }),
    });
    openHead()?.more(tickerSwitch(), breakingSwitch());
    named(n.news.state().symbol);
    clear(root, n.el);
    leave(() => (link.stop(), n.news.stop()));
    await n.news.refresh();
    return;
  }

  if (key === "level2") {
    const initLink = linkParam(q.get("link"), DEFAULT_LINK.level2);
    const sym = lockedSym ?? symbolParam(q.get("symbol")) ?? (initLink !== "none" ? lastLinkSymbol(initLink) : null) ?? symbolParam(localStorage.getItem("ws.symbol")) ?? "SPY";
    const tabRaw = q.get("tab");
    const initTab = tabRaw === "l2" || tabRaw === "ladder" || tabRaw === "tape" ? tabRaw : "both";
    const l2 = level2Panel({
      symbol: () => sym,
      initialTab: initTab,
      onState: (s) => write({ tab: s.tab }),
    });
    const link = linkFor(
      (s) => {
        l2.show(s);
        setTitle(`${s} · Level 2 & Tape`);
        write({ symbol: s });
      },
      () => l2.symbol(),
    );
    addDockBack({
      link: () => link.link(),
      state: () => ({ ...l2.state(), symbol: l2.symbol(), ...(lockedSym ? { symLock: lockedSym } : {}) }),
    });
    setTitle(`${sym} · Level 2 & Tape`);
    clear(root, l2.el);
    leave(() => (link.stop(), l2.stop()));
    await l2.ready;
    return;
  }

  if (key === "trade") {
    const initLink = linkParam(q.get("link"), DEFAULT_LINK.trade);
    const sym = lockedSym ?? symbolParam(q.get("symbol")) ?? (initLink !== "none" ? lastLinkSymbol(initLink) : null) ?? symbolParam(localStorage.getItem("ws.symbol")) ?? "SPY";
    const host = h("div", { class: "ws-trade-host" });
    const el = wpanel(8, "TRADE", "trade", [], host);
    let link!: LinkControl;
    const qt = quickTradePanel(host, {
      symbol: sym,
      onSymbol: (s) => {
        setTitle(`${s} · Quick Trade`);
        write({ symbol: s });
        if (!lockedSym) link.share(s);
      },
    });
    link = linkFor(
      (s) => {
        qt.show(s);
        setTitle(`${s} · Quick Trade`);
        write({ symbol: s });
      },
      () => qt.currentSymbol(),
    );
    addDockBack({
      link: () => link.link(),
      state: () => ({ symbol: qt.currentSymbol(), ...(lockedSym ? { symLock: lockedSym } : {}) }),
    });
    setTitle(`${sym} · Quick Trade`);
    clear(root, el);
    leave(() => (link.stop(), qt.stop()));
    return;
  }

  const a = askjPanel();
  addDockBack({ link: () => "desk", state: () => ({}) });
  setTitle("ASKJ");
  clear(root, a.el);
  leave(() => {});
  await a.claude.refresh();
}
