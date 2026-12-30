import { get, errorOf } from "../api";
import { money, shares, price, nyTime } from "../fmt";
import { h, num, panel, panelHint, note, field, clear, hint } from "../ui";
import { fundPanel, bookTools, history, othersLine } from "./reconcile";
import { paintOptions, leftOut } from "../optionrows";
import { CancelCells, asWorkingOrder, ownCancelAsk } from "../cancelcells";
import { cancelAllMine, cancellable } from "./workspace";
import { alpacaBooksPanel } from "./alpacaticket";
import { webullBooksPanel } from "./webullticket";

const cells = new CancelCells();

const asRow = (b: any, o: any) => ({ ...o, book: b.strategy, mode: b.mode, state: o.status });

export async function desk(root: HTMLElement) {
  clear(root, note("Reading the books and the Gateway…"));
  const r = await get("/api/desk");
  const err = errorOf(r);
  if (err) return clear(root, note(err, "bad"));
  const d = r.data;
  const parts: HTMLElement[] = [];

  if (d.pause) parts.push(note("PAUSE is on: the bots open nothing new. Exits and your own trades still go through.", "warn"));
  if (d.disk && d.disk.state !== "ok")
    parts.push(
      h(
        "p",
        { class: `note ${d.disk.state === "warn" ? "warn" : "bad"}` },
        num(`Disk: ${d.disk.free_gb.toFixed(1)} GB free.`, d.disk.src),
        d.disk.state === "full"
          ? " No new entry is sent until there is room; exits still go once the store takes a write."
          : d.disk.state === "low"
            ? " Nearly full: free space now."
            : " Running low.",
      ),
    );
  if (d.bars_problem)
    parts.push(h("p", { class: "note bad" }, num(`Daily bars cannot be read since ${nyTime(d.bars_problem.since)}.`, d.bars_problem.src), ` ${d.bars_problem.words} (${d.bars_problem.detail})`));
  for (const t of d.settings_notes ?? []) parts.push(note(t, "warn"));
  if (d.read_back?.problem) parts.push(note(`The last read-back of the broker failed: ${d.read_back.problem}. The books show what was booked before it.`, "warn"));
  for (const [name, why] of Object.entries(d.refused ?? {}))
    parts.push(note(`${name} is not trading: ${why}`, "bad"));
  if (d.halts.length)
    parts.push(
      panelHint(
        "Halts",
        "Clears automatically when books and broker match again. Book missing IBKR fills on Missed fill.",
        ...d.halts.map((x: any) =>
          h("div", { class: "row bad" }, num(x.strategy, x.src), ` ${x.reason}: ${x.detail} (since ${nyTime(x.since)})`),
        ),
      ),
    );
  const reload = () => desk(root);
  const rec = h(
    "div",
    { id: "reconcile" },
    ...(d.reconcile?.others ?? []).map(othersLine),
    ...(d.reconcile?.funds ?? []).map((f: any) => fundPanel(f, reload)),
  );
  if (rec.childNodes.length) parts.push(rec);

  const books = h("div", { class: "grid" });
  for (const b of d.books) {
    const pos = b.positions.length
      ? h(
          "table",
          {},
          h("thead", {}, h("tr", {}, h("th", {}, "Symbol"), h("th", {}, "Shares"), h("th", {}, "Avg"), h("th", {}, "Last close"))),
          h(
            "tbody",
            {},
            ...b.positions.flatMap((p: any) => [
              h(
                "tr",
                {},
                h("td", {}, p.symbol),
                h("td", {}, num(shares(p.shares), p.src)),
                h("td", {}, num(price(p.avg_price), p.src)),
                h("td", {}, num(price(p.last_close), p.last_close_src)),
              ),
              h(
                "tr",
                { class: "why" },
                h(
                  "td",
                  { colspan: 4 },
                  "Held by: ",
                  p.reason,
                  p.opened_by ? h("span", { class: "dim" }, " · opened by ", num(p.opened_by.order_ref, p.opened_src)) : null,
                  p.set_by_hand ? h("span", { class: "dim" }, " · set by hand ", num(nyTime(p.set_by_hand), p.set_by_hand_src)) : null,
                ),
              ),
            ]),
          ),
        )
      : h("p", { class: "dim" }, "No positions.");
    const working = b.working.length
      ? h(
          "ul",
          { class: "orders" },
          ...b.working.map((o: any) =>
            h(
              "li",
              {},
              cancellable(asRow(b, o)) ? cells.cell(ownCancelAsk(asWorkingOrder(o), b.mode)) : b.strategy === "me" ? cells.said(`${b.mode}:${o.order_ref}`) : null,
              cancellable(asRow(b, o)) ? " " : null,
              num(o.order_ref, o.src),
              ` ${o.side} ${shares(o.shares)} ${o.symbol} ${o.order_type}`,
              o.limit_price ? ` at ${price(o.limit_price)}` : "",
              o.stop_price ? ` stop ${price(o.stop_price)}` : "",
              h("span", { class: "chip" }, o.status),
            ),
          ),
        )
      : h("p", { class: "dim" }, "No working orders.");
    books.appendChild(
      h(
        "section",
        { class: b.mode === "live" ? "panel book live-book" : "panel book" },
        b.mode === "live" ? h("h2", { class: "live" }, `${b.strategy} `, h("span", { class: "mode live" }, "LIVE")) : h("h2", {}, b.strategy),
        h(
          "div",
          { class: "fields" },
          field("Money", num(money(b.money), b.src)),
          field("Cash", num(money(b.cash), b.src, b.cash < 0 ? "warn" : "")),
          b.borrowed > 0 ? field("Borrowed", num(money(b.borrowed), b.src, "warn")) : null,
          b.cash_put_in ? field("Cash put in", num(money(b.cash_put_in), b.cash_put_in_src)) : null,
          typeof b.result === "number" ? field("Result", h("span", {}, num(money(b.result), b.result_src, b.result < 0 ? "down" : b.result > 0 ? "up" : ""), " ", leftOut(b.strategy, "below"))) : null,
        ),
        bookTools(b, () => desk(root)),
        b.overdraft_words ? note(b.overdraft_words, "warn") : null,
        b.switching ? h("p", { class: "note warn" }, num(`${b.switching.words}.`, b.switching.src), " Cancel it on Strategies.") : null,
        h("h3", {}, "Positions"),
        pos,
        h("h3", {}, "Working orders"),
        working,
      ),
    );
  }

  cells.done();
  const mine = d.books.flatMap((b: any) => (b.working ?? []).map((o: any) => asRow(b, o)));
  const all = cancelAllMine(mine, cells);
  const own = all || cells.told.childNodes.length ? h("div", { class: "cx-own" }, all, cells.told) : null;

  const plans = panel(
    "Next at the open",
    ...d.plans.map((p: any) =>
      h(
        "div",
        { class: "plan" },
        h("h3", {}, p.strategy, " ", h("span", { class: "dim" }, `for the ${p.session} open`)),
        h("p", {}, p.src ? num(p.text, p.src, "prose") : p.text),
        p.refused ? note(`Not trading: ${p.refused}`, "bad") : null,
        ...(p.instructions ?? []).map((x: any) => h("p", { class: "instr" }, num(`Instruction ${x.id}`, x.src), `: ${x.words}, given by ${x.given_by}.`)),
        p.intents.length
          ? h(
              "ul",
              { class: "orders" },
              ...p.intents.map((i: any) =>
                h(
                  "li",
                  {},
                  h("strong", { class: i.side === "BUY" ? "up" : "down" }, i.side),
                  " ",
                  num(shares(i.shares), i.shares_src),
                  ` ${i.symbol} `,
                  num(`about ${money(i.value)}`, i.price_src),
                  ` at ${price(i.est_price)}, ${i.kind}`,
                  i.stop ? `, stop ${price(i.stop)}` : "",
                ),
              ),
            )
          : null,
      ),
    ),
  );

  const opts = h("div", { id: "options" });
  void paintOptions(opts, { hand: true });
  clear(root, ...parts, own, plans, books, alpacaBooksPanel(), alpacaBooksPanel("live"), webullBooksPanel(), webullBooksPanel("live"), opts, d.reconcile ? history(d.reconcile) : null, h("p", { class: "dim small" }, `Read at ${nyTime(d.now)}`, hint("Tap any underlined number to see its source.", "the numbers")));
}
