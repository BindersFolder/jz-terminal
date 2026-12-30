import { get, post, errorOf } from "../api";
import { money, nyTime } from "../fmt";
import { limitProblems, parseTickers, tickerOk, BOOKS } from "../validate";
import { h, num, panel, panelHint, note, clear, hint } from "../ui";
import { tapButtons, type Proof } from "../keys";
import { optionLinesPanel } from "../optionlimits";

function liveCell(b: any, msg: HTMLElement): HTMLElement {
  if (b.live_money == null) return num(b.live ?? "alerts", b.live_src);
  const au = h(
    "select",
    { "aria-label": `${b.strategy} live autonomy` },
    ...["alerts", "approve", "auto"].map((a) => h("option", { value: a, selected: a === (b.live ?? "alerts"), disabled: a === "approve" }, a === "approve" ? "approve (coming)" : a)),
  ) as HTMLSelectElement;
  const m = h("input", { type: "number", min: "0", step: "1", value: b.live_money ?? 0, inputmode: "decimal", "aria-label": `${b.strategy} live money` }) as HTMLInputElement;
  const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": `${b.strategy} screen password`, placeholder: "screen password", hidden: true }) as HTMLInputElement;
  const save = h("button", { type: "button" }, "Save live");
  const send = async (p: Proof) => {
    const body: Record<string, unknown> = { strategy: b.strategy, autonomy: au.value, money: Number(m.value), ...p };
    const r = await post("/api/limits/live", body);
    pw.value = "";
    const e = errorOf(r);
    clear(msg, note(e ?? (r.data.changed.length ? `Saved: ${r.data.changed.join("; ")}.` : "Nothing changed."), e ? "bad" : "good"));
    if (e) pw.focus();
  };
  const taps = tapButtons(`limits_live_money:${b.strategy}`, send, msg);
  taps.hidden = true;
  m.addEventListener("input", () => (pw.hidden = taps.hidden = Number(m.value) === Number(b.live_money ?? 0)));
  save.addEventListener("click", () => send(pw.hidden ? {} : { password: pw.value }));
  return h("span", { class: b.live_mode === "live" ? "live" : "dim" }, au, " $", m, " ", pw, taps, " ", save, b.live_borrow ? h("span", { class: "small" }, ` ${b.live_borrow}`) : null);
}

export async function limits(root: HTMLElement) {
  clear(root, note("Reading…"));
  const r = await get("/api/limits");
  const err = errorOf(r);
  if (err) return clear(root, note(err, "bad"));
  const d = r.data;
  const msg = h("div", { "aria-live": "polite" });

  const rows = d.books.map((b: any) => {
    const po = h("input", { type: "number", min: "1", step: "1", value: b.per_order ?? "", inputmode: "decimal", "aria-label": `${b.strategy} per order` }) as HTMLInputElement;
    const pd = h("input", { type: "number", min: "1", step: "1", value: b.per_day ?? "", inputmode: "decimal", "aria-label": `${b.strategy} per day` }) as HTMLInputElement;
    const au = h(
      "select",
      { "aria-label": `${b.strategy} paper autonomy` },
      ...["alerts", "approve", "auto"].map((a) =>
        h("option", { value: a, selected: a === (b.paper ?? "alerts"), disabled: a === "approve" && !d.approve_ready }, a === "approve" && !d.approve_ready ? "approve (coming)" : a),
      ),
    ) as HTMLSelectElement;
    return { b, po, pd, au };
  });
  const meMoney = h("input", { type: "number", min: "1", step: "1", value: d.me_money ?? "", inputmode: "decimal", "aria-label": "me book money" }) as HTMLInputElement;
  const save = h("button", { type: "button", class: "primary" }, "Save limits") as HTMLButtonElement;
  save.addEventListener("click", async () => {
    const lim = rows.map((x: any) => ({ strategy: x.b.strategy, per_order: Number(x.po.value), per_day: Number(x.pd.value) }));
    const m = meMoney.value === "" ? null : Number(meMoney.value);
    const problems = limitProblems(lim, m);
    if (problems.length) return clear(msg, note(problems.join(" "), "bad"));
    const body: any = { limits: {}, autonomy_paper: {} };
    for (const l of lim) body.limits[l.strategy] = { per_order: l.per_order, per_day: l.per_day };
    for (const x of rows) body.autonomy_paper[x.b.strategy] = x.au.value;
    if (m !== null) body.me_money = m;
    const res = await post("/api/limits", body);
    const e = errorOf(res);
    if (e) return clear(msg, note(e, "bad"));
    clear(msg, note(res.data.changed.length ? `Saved: ${res.data.changed.join("; ")}. The ticket uses it now; the bots at their next run.` : "Nothing changed.", "good"));
  });

  const caps = panelHint(
    "Limits and autonomy",
    "Per-book limits (paper and live). Limits never stop orders that reduce or close a position. Stops work 9:30-4:00 only.",
    ...(d.file_notes ?? []).map((t: string) => note(t, "warn")),
    h(
      "table",
      { class: "edit" },
      h("thead", {}, h("tr", {}, h("th", {}, "Book"), h("th", {}, "Per order $"), h("th", {}, "Per day $"), h("th", {}, "Paper", hint(d.approve_words ?? "Approve is coming: nothing reads a Telegram YES yet.", "approve")), h("th", {}, "Live"))),
      h(
        "tbody",
        {},
        ...rows.map((x: any) =>
          h(
            "tr",
            {},
            h("td", {}, num(x.b.strategy, `${x.b.limits_src}; ${x.b.autonomy_src}`)),
            h("td", {}, h("span", { class: "label cell-label" }, "Per order $"), x.po),
            h("td", {}, h("span", { class: "label cell-label" }, "Per day $"), x.pd),
            h("td", {}, h("span", { class: "label cell-label" }, "Paper autonomy"), x.au),
            h("td", {}, h("span", { class: "label cell-label" }, "Live"), liveCell(x.b, msg)),
          ),
        ),
      ),
    ),
    h("label", { class: "row" }, h("span", {}, "me book's paper money $ ", hint("Adjusts paper cash; cannot drop below invested amount.", "the me book's money")), meMoney, " ", num(`now ${money(d.me_money)}`, d.me_money_src)),
    save,
    msg,
  );

  const items: { name: HTMLInputElement; tickers: HTMLInputElement; on: HTMLInputElement; row: HTMLElement }[] = [];
  const list = h("div", { class: "items" });
  const xmsg = h("div", { "aria-live": "polite" });
  function addItem(name = "", tickers: string[] = [], on = true) {
    const it = {
      name: h("input", { value: name, placeholder: "Name", "aria-label": "Item name" }) as HTMLInputElement,
      tickers: h("input", { value: tickers.join(", "), placeholder: "Tickers, e.g. MSFT, META", autocapitalize: "characters", "aria-label": "Tickers" }) as HTMLInputElement,
      on: h("input", { type: "checkbox", checked: on, "aria-label": "On" }) as HTMLInputElement,
      row: h("div", { class: "item" }),
    };
    const rm = h("button", { type: "button", class: "quiet" }, "Remove");
    rm.addEventListener("click", () => {
      it.row.remove();
      items.splice(items.indexOf(it), 1);
    });
    it.row.append(it.name, it.tickers, h("label", {}, it.on, " on"), rm);
    items.push(it);
    list.appendChild(it.row);
  }
  for (const i of d.exclusions ?? []) addItem(i.name, i.tickers, i.on);
  const saveX = h("button", { type: "button", class: "primary" }, "Save checklist");
  saveX.addEventListener("click", async () => {
    const body = { items: items.map((i) => ({ name: i.name.value.trim(), tickers: parseTickers(i.tickers.value), on: i.on.checked })) };
    const bad = body.items.flatMap((i, n) => [
      ...(i.name ? [] : [`Item ${n + 1} needs a name.`]),
      ...(i.tickers.length ? [] : [`Item ${n + 1} needs a ticker.`]),
      ...i.tickers.filter((t) => !tickerOk(t)).map((t) => `"${t}" is not a ticker.`),
    ]);
    if (bad.length) return clear(xmsg, note(bad.join(" "), "bad"));
    const res = await post("/api/exclusions", body);
    const e = errorOf(res);
    clear(xmsg, e ? note(e, "bad") : note("Saved. The engine reads it at every order.", "good"));
  });
  const addBtn = h("button", { type: "button" }, "Add item");
  addBtn.addEventListener("click", () => addItem());

  const who = h("select", { "aria-label": "Book" }, ...BOOKS.map((b) => h("option", { value: b }, b))) as HTMLSelectElement;
  const tick = h("input", { placeholder: "Ticker", autocapitalize: "characters", "aria-label": "Ticker" }) as HTMLInputElement;
  const amsg = h("div", { "aria-live": "polite" });
  const allow = h("button", { type: "button" }, "Allow once");
  allow.addEventListener("click", async () => {
    if (!tickerOk(tick.value)) return clear(amsg, note("Type a ticker.", "bad"));
    const res = await post("/api/exclusions/allow", { strategy: who.value, symbol: tick.value.trim().toUpperCase() });
    const e = errorOf(res);
    if (e) return clear(amsg, note(e, "bad"));
    limits(root);
  });

  const excl = panel(
    "Exclusion checklist",
    d.exclusions_problem ? note(`The checklist cannot be read and no good copy is kept, so every bot entry is blocked: ${d.exclusions_problem}`, "bad") : null,
    d.exclusions_note ? note(d.exclusions_note, "warn") : null,
    h("p", { class: "dim small" }, num("config/exclusions.yaml", d.exclusions_src), hint("Active items block bots and warn on your ticket.", "the exclusion checklist")),
    list,
    h("div", { class: "actions" }, addBtn, saveX),
    xmsg,
    h("h3", {}, "Allow one ticker for one trade", hint("Overrides an active exclusion for one book until the next session close.", "allowances")),
    h("div", { class: "actions" }, who, tick, allow),
    amsg,
    d.allowances.length
      ? h(
          "ul",
          { class: "small" },
          ...d.allowances.map((a: any) => {
            const li = h(
              "li",
              {},
              `${a.strategy} ${a.symbol}, given ${nyTime(a.created_at)}: `,
              a.state === "used" ? `used by ${a.used_ref}` : a.state === "open" ? `open until ${a.expires_at ? nyTime(a.expires_at) : "used"} ` : a.state,
            );
            if (a.state === "open") {
              const back = h("button", { type: "button", class: "quiet" }, "Take back");
              back.addEventListener("click", async () => {
                const res = await post("/api/exclusions/allow/revoke", { id: a.id });
                const e = errorOf(res);
                if (e) return clear(amsg, note(e, "bad"));
                limits(root);
              });
              li.appendChild(back);
            }
            return li;
          }),
        )
      : null,
  );

  const changes = panel(
    "Changes made here",
    d.changes.length
      ? h(
          "ul",
          { class: "log" },
          ...d.changes.map((c: any) =>
            h("li", {}, h("span", { class: "dim" }, nyTime(c.created_at), " "), h("strong", {}, c.what), " ", c.before ? `${c.before} → ` : "", c.after),
          ),
        )
      : h("p", { class: "dim" }, "None yet."),
  );

  const optLines = h("div", {});
  void optionLinesPanel().then((p) => clear(optLines, p));
  clear(root, caps, optLines, schwabLimits(), excl, changes);
}

export function schwabLimits(): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const per = h("input", { type: "number", min: "0", step: "1", inputmode: "decimal", "aria-label": "Schwab per order, dollars" }) as HTMLInputElement;
  const day = h("input", { type: "number", min: "0", step: "1", inputmode: "numeric", "aria-label": "Schwab orders a day" }) as HTMLInputElement;
  const far = h("input", { type: "number", min: "0.5", step: "0.5", inputmode: "decimal", "aria-label": "Schwab: ask when a limit is this far through the market, percent" }) as HTMLInputElement;
  const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password" }) as HTMLInputElement;
  const today = h("span", { class: "small" });
  const save = h("button", { type: "button", class: "real" }, "Save") as HTMLButtonElement;
  const box = panelHint(
    "Schwab ticket",
    "Real money at Schwab. The note can start at up to $5,000 per buy and 50 orders/day. Limits farther through the market ask before Preview. Changes need screen password.",
    h("p", {}, "A buy over these shows a note at Preview and can still be sent. Sales count in the day's orders."),
    h("div", { class: "row" }, h("label", {}, "Per order $", per), " ", h("label", {}, "Orders a day ", day), " ", h("label", {}, "Ask past % ", far), " ", h("label", {}, "Password ", pw), " ", save),
    today,
    msg,
  );
  void (async () => {
    const r = await get("/api/schwab/ticket/limits");
    const e = errorOf(r) ?? r.data.problem;
    if (e) clear(msg, note(e, "bad"));
    const l = r.data?.limits;
    if (l) {
      per.value = String(l.per_order_cents / 100);
      day.value = String(l.per_day);
      far.value = String(l.far_pct);
    }
    const sales = typeof r.data?.today_sales === "number" ? `, ${r.data.today_sales} of them sales of what you hold` : "";
    clear(today, num(`${r.data?.today_count ?? "—"} sent today${sales}`, "table schwab_orders, place rows since New York's midnight"));
  })();
  const send = async (p: Proof) => {
    const r = await post("/api/schwab/ticket/limits", { per_order_dollars: Number(per.value), per_day: Number(day.value), far_pct: Number(far.value), ...p });
    pw.value = "";
    const e = errorOf(r);
    clear(msg, note(e ?? "Saved.", e ? "bad" : "good"));
    if (e) pw.focus();
  };
  save.addEventListener("click", () => send({ password: pw.value }));
  save.after(tapButtons("schwab_limits", send, msg));
  return box;
}
