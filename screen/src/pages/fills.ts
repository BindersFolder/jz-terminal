import { get, post, errorOf } from "../api";
import { localToRfc3339, shares } from "../fmt";
import { h, num, panel, panelHint, note, clear } from "../ui";

export async function fills(root: HTMLElement, mode = "paper") {
  clear(root, note("Reading…"));
  const r = await get(`/api/fills/candidates${mode === "live" ? "?mode=live" : ""}`);
  const err = errorOf(r);
  if (err) return clear(root, note(err, "bad"));
  const d = r.data;
  const side = h("div", { class: "row" });
  for (const m of ["paper", "live"]) {
    const b = h("button", { type: "button", "aria-pressed": m === mode ? "true" : "false", class: m === "live" && m === mode ? "live" : "" }, m.toUpperCase());
    b.addEventListener("click", () => m !== mode && fills(root, m));
    side.append(b, " ");
  }
  const liveMsg = h("div", { "aria-live": "polite" });
  if (mode === "live" && !d.live_logged_in) {
    const go = h("button", { type: "button" }, "LOG IN LIVE");
    go.addEventListener("click", async () => {
      const x = await post("/api/live/connect", {});
      clear(liveMsg, note(errorOf(x) ?? x.data.words, errorOf(x) ? "bad" : "good"));
    });
    side.append(go);
  }
  const out = h("div", { "aria-live": "polite" });
  const refSel = h(
    "select",
    { name: "order_ref", required: true },
    h("option", { value: "" }, "Pick the order"),
    ...d.orders.map((o: any) => h("option", { value: o.order_ref }, `${o.order_ref}: ${o.side} ${shares(o.shares)} ${o.symbol}, ${o.status}, ${shares(o.booked)} booked`)),
  );
  const form = h(
    "form",
    { class: "ticket" },
    h("label", { class: "row" }, "Order ", refSel),
    h("label", { class: "row" }, "Shares ", h("input", { name: "shares", type: "number", min: "1", step: "1", required: true })),
    h("label", { class: "row" }, "Price $ ", h("input", { name: "price", type: "number", min: "0.0001", step: "0.0001", required: true })),
    h("label", { class: "row" }, "Commission $ ", h("input", { name: "commission", type: "number", min: "0", step: "0.0001", required: true })),
    h("label", { class: "row" }, "Filled at (your clock) ", h("input", { name: "filled_at", type: "datetime-local", step: "1", required: true })),
    h("label", { class: "row" }, h("input", { name: "again", type: "checkbox" }), " Second fill, like one already booked"),
    h("label", { class: "row" }, "Order ref on the statement ", h("input", { name: "statement_ref", autocomplete: "off", spellcheck: "false", "aria-label": "Order reference as IBKR's statement shows it" })),
    h("button", { type: "submit", class: "primary" }, "Book this fill"),
  ) as HTMLFormElement;
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const f = new FormData(form);
    const at = localToRfc3339(String(f.get("filled_at") ?? ""));
    if (!at) return clear(out, note("Give the time of the fill.", "bad"));
    const res = await post("/api/fills/manual", {
      order_ref: String(f.get("order_ref")),
      shares: Number(f.get("shares")),
      price: Number(f.get("price")),
      commission: Number(f.get("commission")),
      filled_at: at,
      again: f.get("again") === "on",
      statement_ref: String(f.get("statement_ref") ?? ""),
      mode,
    });
    const e2 = errorOf(res);
    if (e2) return clear(out, note(e2, "bad"));
    const x = res.data;
    clear(
      out,
      note(`${x.order_ref}: ${x.outcome}.`, x.outcome === "Booked" ? "good" : "warn"),
      !x.read_back
        ? note("The broker could not be read back, so the halt stays until the next read-back.", "warn")
        : x.books_match
          ? note("The books match the broker again; the halt is cleared.", "good")
          : note(`The books still differ: ${x.mismatches.join("; ")}`, "bad"),
      ...x.halts.map((t: string) => note(`Still halted: ${t}`, "bad")),
    );
  });
  const back = h("div", { "aria-live": "polite" });
  const byHand = d.by_hand?.length
    ? h(
        "ul",
        { class: "small" },
        ...d.by_hand.map((f: any) => {
          const why = h("input", { placeholder: "Why it was wrong", maxlength: "200", "aria-label": "Why it was wrong" }) as HTMLInputElement;
          const btn = h("button", { type: "button", class: "quiet" }, "Take back");
          btn.addEventListener("click", async () => {
            if (!why.value.trim()) return clear(back, note("Say why it was wrong.", "bad"));
            const res = await post("/api/fills/manual/take-back", { exec_id: f.exec_id, why: why.value.trim(), mode });
            const e = errorOf(res);
            if (e) return clear(back, note(e, "bad"));
            fills(root, mode);
          });
          return h("li", {}, num(`${f.order_ref}: ${f.side} ${shares(f.shares)} ${f.symbol} at $${f.price}`, f.src), " ", why, btn);
        }),
      )
    : h("p", { class: "dim" }, "None booked by hand.");
  const takenBack = d.taken_back?.length
    ? h("ul", { class: "small dim" }, ...d.taken_back.map((f: any) => h("li", {}, num(`${f.order_ref}: ${f.side} ${shares(f.shares)} ${f.symbol} at $${f.price}`, f.src), ` taken back ${f.taken_back_at}: ${f.why}`)))
    : null;
  clear(
    root,
    panelHint(
      "Book a missed fill",
      "Book a fill from IBKR's statement when the API missed it. Halts clear once books match the broker. LIVE checks against the live account (requires live Gateway login).",
      side,
      liveMsg,
      d.halts.length ? h("ul", {}, ...d.halts.map((x: any) => h("li", { class: "bad" }, num(x.strategy, x.src ?? d.halts_src), ` halted: ${x.detail}`))) : note("No halts now.", "good"),
      d.halts.length ? h("a", { href: "/books#reconcile", class: "button" }, "Reconcile") : null,
      d.orders.length ? null : note("No order is waiting for a fill.", "info"),
      form,
      out,
    ),
    panel("Fills booked by hand", byHand, back, takenBack),
  );
}
