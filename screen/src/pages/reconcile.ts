import { post, errorOf } from "../api";
import { money, shares, price, nyTime } from "../fmt";
import { h, num, note, hint } from "../ui";
import { tapButtons, type Proof } from "../keys";

type Extra = { confirm?: true } & Proof;
type Refusal = { text: string; status: number };

const proofRefused = (e: Refusal) => e.status === 429 || (e.status === 403 && /^(wrong password|the key was not taken)/.test(e.text));

export function act(label: string, live: boolean, out: HTMLElement, run: (x: Extra) => Promise<Refusal | null>, action = ""): HTMLElement {
  const wrap = h("span", { class: "act" });
  const first = h("button", { type: "button", class: live ? "send-live" : "" }, label) as HTMLButtonElement;
  const ask = () => {
    const pw = live ? (h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password", placeholder: "screen password" }) as HTMLInputElement) : null;
    const yes = h("button", { type: "button", class: live ? "send-live" : "go" }, "Confirm") as HTMLButtonElement;
    const no = h("button", { type: "button", class: "mini" }, "Cancel");
    no.addEventListener("click", () => wrap.replaceChildren(first));
    const taps = pw && action ? tapButtons(action, (p) => send(p), out) : null;
    let sending = false;
    const busy = (on: boolean) => {
      sending = on;
      yes.disabled = on;
      taps?.querySelectorAll("button").forEach((b) => ((b as HTMLButtonElement).disabled = on));
    };
    const send = async (x: Extra) => {
      if (sending) return;
      busy(true);
      const err = await run(x);
      busy(false);
      if (pw) pw.value = "";
      if (err) out.replaceChildren(note(err.text, "bad"));
      if (err && pw && proofRefused(err)) return pw.focus();
      wrap.replaceChildren(first);
    };
    yes.addEventListener("click", () => send(live ? { password: pw!.value } : { confirm: true }));
    wrap.replaceChildren(...(pw ? [pw] : []), yes, ...(taps ? [taps] : []), no);
  };
  first.addEventListener("click", ask);
  wrap.appendChild(first);
  return wrap;
}

const said = (out: HTMLElement, r: { status: number; data: any }, reload: () => void): Refusal | null => {
  const err = errorOf(r);
  if (err) return { text: err, status: r.status };
  out.replaceChildren(note(r.data.words ?? "Done.", r.data.warn ? "bad" : "good"), r.data.broker ? note(r.data.broker, "warn") : "");
  setTimeout(reload, 1500);
  return null;
};

export function othersLine(o: any): HTMLElement {
  return h("p", { class: "note info", id: `others-${o.account}-${o.symbol}` }, num(o.words, o.src));
}

export function fundPanel(f: any, reload: () => void): HTMLElement {
  const live = f.account === "live";
  const out = h("div", { class: "out" });
  const body = h("div", {});
  const look = h("button", { type: "button" }, "Look") as HTMLButtonElement;
  look.addEventListener("click", async () => {
    look.disabled = true;
    body.replaceChildren(note("Reading the broker…"));
    const r = await post("/api/reconcile/look", { account: f.account, symbol: f.symbol });
    look.disabled = false;
    const err = errorOf(r);
    if (err) return body.replaceChildren(note(err, "bad"));
    body.replaceChildren(lookView(r.data, f, out, reload));
  });
  return h(
    "section",
    { class: live ? "panel reconcile live-book" : "panel reconcile", id: `reconcile-${f.account}-${f.symbol}` },
    h(
      "h2",
      {},
      `Reconcile ${f.symbol} `,
      live ? h("span", { class: "live-mark" }, "REAL MONEY") : h("span", { class: "mode" }, "PAPER"),
      hint(
        "Match broker adjusts book shares (no trade; Undo until next order). Buy/Sell difference places one limit order for the gap. Reads broker first (paused 8:20–9:35 am)." +
          (live ? " LIVE: requires screen password; real money. My trade assigns your IBKR app trade. Buy/Sell difference disabled on live." : ""),
        "Reconcile",
      ),
    ),
    h("p", {}, num(f.text, f.src, "prose")),
    f.can_act ? look : note("The live Gateway is not logged in: LOG IN LIVE on Missed fill first.", "warn"),
    body,
    out,
  );
}

function lookView(l: any, f: any, out: HTMLElement, reload: () => void): HTMLElement {
  const live = l.account === "live";
  const inputs: Record<string, HTMLInputElement> = {};
  const rows = l.books.map((b: any) => {
    const i = h("input", { type: "number", min: "0", step: "1", value: String(l.proposal[b.strategy] ?? b.shares), "aria-label": `${b.strategy} after` }) as HTMLInputElement;
    inputs[b.strategy] = i;
    return h("tr", {}, h("td", {}, b.strategy), h("td", {}, num(shares(b.shares), b.src)), h("td", {}, i));
  });
  const sum = h("p", { class: "dim small" });
  const worth = h("p", { class: "dim small value-line" });
  const total = () => Object.values(inputs).reduce((a, i) => a + (Number(i.value) || 0), 0);
  const priceIn = h("input", { type: "number", min: "0", step: "0.01", "aria-label": "Price for shares added", placeholder: l.last_close ? `${l.last_close.close} (last close)` : "price" }) as HTMLInputElement;
  const check = () => {
    sum.textContent = `After adds up to ${total()}; the broker holds ${l.broker} for the books.`;
    const p = priceIn.value ? Number(priceIn.value) : (l.last_close?.close ?? 0);
    const parts = l.books.map((b: any) => {
      const d = (Number(inputs[b.strategy].value) || 0) - b.shares;
      const v = d < 0 ? -d * b.avg_price : -d * p;
      return `${b.strategy} ${v >= 0 ? "+" : ""}${money(v)}`;
    });
    worth.textContent = `Adjust cash by its value: ${parts.join(", ")}`;
  };
  Object.values(inputs).forEach((i) => i.addEventListener("input", check));
  priceIn.addEventListener("input", check);
  check();
  const cash = h(
    "select",
    { "aria-label": "Cash" },
    h("option", { value: "none" }, "Cash unchanged"),
    h("option", { value: "value" }, "Adjust cash by its value"),
    h("option", { value: "money" }, "Start again at its money"),
  ) as HTMLSelectElement;
  const diff = l.difference as number;
  const blocked = (l.blocked as string[]).map((b) => note(b, "warn"));
  if (l.other_kinds) blocked.unshift(note(l.other_kinds, "info"));
  const match = act("Match broker", live, out, async (x) => {
    const sharesBy: Record<string, number> = {};
    for (const [k, i] of Object.entries(inputs)) sharesBy[k] = Number(i.value) || 0;
    const p = priceIn.value ? Number(priceIn.value) : undefined;
    const r = await post("/api/reconcile/books", { account: l.account, symbol: l.symbol, shares: sharesBy, price: p, cash: cash.value, ...x });
    return said(out, r, reload);
  }, `reconcile:books:${String(l.symbol).toUpperCase()}`);
  const orderArea = h("span", {});
  const orderBtn = h("button", { type: "button" }, diff > 0 ? "Buy difference" : "Sell difference") as HTMLButtonElement;
  const closed: string | null = f.order_closed ?? null;
  if (closed) {
    orderBtn.disabled = true;
    orderBtn.title = closed;
    orderArea.replaceChildren(h("span", { class: "dim small" }, closed));
  }
  orderBtn.addEventListener("click", async () => {
    orderBtn.disabled = true;
    const r = await post("/api/reconcile/order/preview", { account: l.account, symbol: l.symbol });
    orderBtn.disabled = false;
    const err = errorOf(r);
    if (err) return out.replaceChildren(note(err, "bad"));
    const p = r.data;
    out.replaceChildren(note(`Preview: ${p.words}`, live ? "warn" : "info"));
    orderArea.replaceChildren(
      act(`Send ${p.side} ${p.shares}`, live, out, async (x) => {
        const s = await post("/api/reconcile/order/send", { account: l.account, symbol: l.symbol, preview_id: p.preview_id, side: p.side, shares: p.shares, limit: p.limit, ...x });
        return said(out, s, reload);
      }, `reconcile:order:${String(l.symbol).toUpperCase()}`),
    );
  });
  const mine = live
    ? (() => {
        const b = h("button", { type: "button" }, "My trade") as HTMLButtonElement;
        b.addEventListener("click", async () => {
          const who = (f.halted as string[])[0] ?? l.books[0]?.strategy;
          const r = await post("/api/live/own-trade", { strategy: who, symbol: l.symbol });
          const err = errorOf(r);
          out.replaceChildren(note(err ?? r.data.words, err ? "bad" : "good"));
          if (!err) setTimeout(reload, 1500);
        });
        return b;
      })()
    : null;
  return h(
    "div",
    {},
    h(
      "table",
      {},
      h("thead", {}, h("tr", {}, h("th", {}, "Book"), h("th", {}, "Holds"), h("th", {}, "After"))),
      h("tbody", {}, ...rows),
    ),
    h("p", {}, "Broker: ", num(shares(l.broker), l.broker_src), live ? [" (the account ", num(shares(l.account_holds), l.broker_src), " less your own ", num(shares(l.own), l.own_src), ")"] : "", ` · difference ${diff > 0 ? "+" : ""}${diff} · read ${nyTime(l.read_at)}`),
    sum,
    worth,
    h("p", {}, "Shares added at ", priceIn, l.last_close ? h("span", { class: "dim" }, " empty: last close ", num(price(l.last_close.close), l.last_close.src)) : "", " ", cash),
    ...blocked,
    h("div", { class: "actions" }, mine, match, orderBtn, orderArea),
  );
}

export function bookTools(b: any, reload: () => void): HTMLElement {
  const live = b.mode === "live";
  const out = h("div", { class: "out" });
  const form = h("div", { class: "cash-form", hidden: true });
  const how = h("select", { "aria-label": "How" }, h("option", { value: "add" }, "Add"), h("option", { value: "take" }, "Take out"), h("option", { value: "set" }, "Set to")) as HTMLSelectElement;
  const amount = h("input", { type: "number", min: "0", step: "0.01", "aria-label": "Amount", placeholder: "$" }) as HTMLInputElement;
  const reason = h(
    "select",
    { "aria-label": "Reason" },
    h("option", { value: "deposit" }, "deposit"),
    h("option", { value: "withdrawal" }, "withdrawal"),
    h("option", { value: "correction" }, "correction"),
    h("option", { value: "reset" }, "reset to the starting amount"),
  ) as HTMLSelectElement;
  form.append(
    how,
    amount,
    reason,
    act("Save", live, out, async (x) => {
      const r = await post("/api/reconcile/cash", { account: b.mode, strategy: b.strategy, how: how.value, amount: Number(amount.value), reason: reason.value, ...x });
      return said(out, r, reload);
    }, `reconcile:cash:${b.strategy}`),
    live ? note("The terminal's books only: no money moves at the broker.", "warn") : "",
  );
  const open = h("button", { type: "button", class: "mini" }, "Set cash");
  open.addEventListener("click", () => (form.hidden = !form.hidden));
  const undo = b.undo
    ? [
        act("Undo", live, out, async (x) => {
          const r = await post("/api/reconcile/undo", { account: b.mode, strategy: b.strategy, ...x });
          return said(out, r, reload);
        }, `reconcile:undo:${b.strategy}`),
        hint(`Takes back: ${(b.undo.words as string[]).join("; ")}`, "Undo"),
      ]
    : [];
  return h("div", { class: "book-tools" }, open, ...undo, form, out);
}

const commissionWords = (c: unknown): string =>
  c === null || c === undefined ? "" : typeof c === "number" ? `, commission ${money(c)}` : `, commission ${c}`;

export function history(r: any): HTMLElement | null {
  const lines = [
    ...(r.orders ?? []).map((o: any) => `${o.account === "live" ? "LIVE " : ""}${o.order_ref}: ${o.side} ${o.shares} ${o.symbol} at ${money(o.limit)}, ${o.status}, ${o.filled} filled${commissionWords(o.commission)}`),
    ...(r.adjustments ?? []).map((a: any) => `${a.account === "live" ? "LIVE " : ""}${a.id}${a.undone_at ? " (taken back)" : ""}: ${a.words}`),
  ];
  if (!lines.length) return null;
  return h("p", { class: "dim small" }, "Reconcile orders and adjustments", hint(lines.join(" · "), "reconcile history"));
}
