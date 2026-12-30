import { h, clear, num, type Child } from "../ui";
import { money } from "../fmt";
import { haltList } from "../halts";
import { aggregateHoldings, buildGroupedSections, loadAccountsLayout, type AccountsModeFilter } from "../accountsLayout";
import { STRIP_EVERY_MS, oldMark, pnlResult, tone, type Acct, type Figure } from "../money";
import { linkControl, linkParam, params, setParams, type WindowPlace } from "../windows";
import { accountsReader, holdingLinks, holdingsTable, isHeld, modeCell, moneyCols, moneyPart } from "./accounts";
import { deskPoll, ordersPanel } from "./workspace";

const figure = (a: Acct, ...keys: string[]): Figure | undefined => keys.map((k) => a.figures.find((f) => f.key === k)).find(Boolean);
const worth = (a: Acct) => figure(a, "equity", "portfolio_value")?.value ?? a.available;

/** An account with money or anything in it is in view, also one that could not be read just now. */
const inView = (a: Acct) => isHeld(a) || (a.read && !!worth(a));
const unread = (a: Acct) => !a.read || !!a.problem;

/** Money: every account, what they hold and today's orders, in one set of columns. */
export function moneyPage(root: HTMLElement, place: WindowPlace) {
  let accts: Acct[] = [];
  let at = Date.now();
  let broker = "ALL";
  let mode: AccountsModeFilter = "all";
  let rest = false;
  /** The holding whose actions are open, by its account and symbol. */
  let picked: string | null = null;

  const link = linkControl({ initial: linkParam(params().get("link"), "1"), onSymbol: () => {}, onChange: (v) => setParams({ link: v }) });
  setParams({ link: link.link() });

  const restBtn = h("button", { type: "button", onclick: () => ((rest = !rest), draw()) }) as HTMLButtonElement;
  const acctBody = h("div", {});
  const heldBody = h("div", {});
  const halts = haltList(root);
  const orders = ordersPanel((s) => link.share(s), (b, live) => (broker === "ALL" || b === broker.toLowerCase()) && (mode === "all" || live === (mode === "live")));

  const show = (d: any) => {
    accts = d.accounts;
    at = Date.now();
    draw();
  };
  const reader = accountsReader(root, show, STRIP_EVERY_MS);

  const again = () => {
    draw();
    orders.redraw();
  };
  const brokerSel = h("select", { "aria-label": "Broker", onchange: () => ((broker = brokerSel.value), again()) }, h("option", { value: "ALL" }, "All brokers")) as HTMLSelectElement;
  const modeSel = h(
    "select",
    { "aria-label": "PAPER or LIVE", onchange: () => ((mode = modeSel.value as AccountsModeFilter), again()) },
    ...[["all", "LIVE and PAPER"], ["live", "LIVE"], ["paper", "PAPER"]].map(([v, t]) => h("option", { value: v }, t)),
  ) as HTMLSelectElement;
  const tools = h("span", { class: "win-tools" }, brokerSel, modeSel, reader.refresh, h("a", { href: "/accounts", "data-nav": "1", class: "btn" }, "Accounts page"), link.wrap);
  place.more(tools);

  const pnl = (a: Acct, key: string): Child => {
    const p = a.pnls.find((x) => x.key === key);
    return p ? num(pnlResult(p).replace(" ≈", "\u00a0≈"), `${p.label}: ${p.src}`, tone(p.dollars)) : "—";
  };
  const amount = (a: Acct, f: Figure | undefined, or: number | null): Child => (f ? num(money(f.value), `${f.src}; read ${a.read_at ?? "—"}`) : money(or));
  /** What is wrong with an account. Not read is amber: what it holds is not known. Old figures are only while it holds something. */
  const marks = (a: Acct, since: number): Child => {
    const old = a.reading ? h("span", { class: "small dim" }, " reading…") : (oldMark(a, since) ?? (a.read ? null : h("span", { class: "small warn" }, " balance not read")));
    if (old && a.read && !isHeld(a)) old.className = "small dim";
    return [old, a.read && !a.positions_read ? h("span", { class: "small warn" }, " positions not read") : null, a.blocked ? h("span", { class: "small warn", title: a.blocked }, " orders off") : null]
      .filter((x) => x !== null)
      .flatMap((x, i) => (i ? [" ·", x] : [x]));
  };
  const acctRow = (a: Acct, since: number) =>
    h(
      "tr",
      { "data-acct-key": a.key },
      h("td", { colspan: "2" }, a.label, marks(a, since)),
      modeCell(a),
      h("td", { class: "r", colspan: "3" }, amount(a, figure(a, "buying_power"), a.available)),
      h("td", { class: "r" }, amount(a, figure(a, "equity", "portfolio_value"), null)),
      h("td", { class: "r" }, pnl(a, "open")),
      h("td", { class: "r" }, pnl(a, "day")),
    );

  function draw() {
    const since = (Date.now() - at) / 1000;
    const prefs = { ...loadAccountsLayout(), brokerFilter: broker, modeFilter: mode, hideZero: false };
    const mine = buildGroupedSections(accts, prefs).sections.flatMap((s) => s.accounts).sort((a, b) => Number(b.live) - Number(a.live));
    const main = mine.some(inView) ? mine.filter(inView) : mine;
    const others = mine.filter((a) => !main.includes(a));
    const blind = others.filter(unread).length;

    restBtn.hidden = !others.length;
    restBtn.textContent = rest ? "Fewer ▴" : `${others.length} more${blind ? `, ${blind} not read` : ""} ▾`;
    restBtn.setAttribute("aria-expanded", String(rest));
    clear(
      acctBody,
      mine.length
        ? h(
            "table",
            { class: "dense" },
            moneyCols(),
            h(
              "thead",
              {},
              h("tr", {}, h("th", { colspan: "2" }, "Account"), h("th", {}, "Mode"), h("th", { class: "r", colspan: "3" }, "Buying power"), ...["Value", "Open", "Day"].map((t) => h("th", { class: "r" }, t))),
            ),
            h("tbody", {}, ...[...main, ...(rest ? others : [])].map((a) => acctRow(a, since))),
          )
        : h("p", { class: "dim" }, accts.length ? "No account here." : "Reading the accounts…"),
    );

    const held = aggregateHoldings(mine).positions;
    const key = (r: { acctKey: string; symbol: string }) => `${r.acctKey} ${r.symbol}`;
    clear(
      heldBody,
      held.length
        ? holdingsTable(
            held,
            since,
            (r) =>
              h(
                "button",
                {
                  type: "button",
                  class: "link sym",
                  "aria-expanded": String(picked === key(r)),
                  onclick: () => {
                    picked = picked === key(r) ? null : key(r);
                    if (picked) link.share(r.symbol);
                    draw();
                  },
                },
                r.symbol,
              ),
            { under: (r) => (picked === key(r) ? holdingLinks(r.symbol) : null) },
          )
        : h("p", { class: "dim" }, accts.length ? "Nothing held." : "Reading the accounts…"),
    );

    const brokers = [...new Set(accts.filter((a) => !a.hidden).map((a) => a.broker))].sort();
    if (brokers.join() !== [...brokerSel.options].slice(1).map((o) => o.value).join()) clear(brokerSel, h("option", { value: "ALL" }, "All brokers"), ...brokers.map((b) => h("option", { value: b }, b)));
    brokerSel.value = broker;
    // The head's "⋯" says what is left out.
    tools.dataset.odd = [broker === "ALL" ? "" : broker, mode === "all" ? "" : `${mode.toUpperCase()} only`].filter(Boolean).join(", ");
  }

  const poll = deskPoll(root, orders.set);
  clear(root, h("div", { class: "money-page" }, poll.head, moneyPart("Accounts", [reader.said, restBtn], acctBody), moneyPart("Holdings", [halts.el], heldBody), orders.el));
  draw();
  void reader.read();
  const timer = setInterval(() => {
    if (acctBody.isConnected) return draw();
    clearInterval(timer);
    halts.dispose();
    orders.stop?.();
    link.stop();
    poll.stop();
  }, STRIP_EVERY_MS);
}
