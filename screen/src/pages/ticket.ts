import { get, post, errorOf } from "../api";
import { draftWords } from "../claude";
import { ticketControl, ticketForm, type Ticket, type TicketControl } from "../ibkrticket";
import { getServerPhase, workingOrderSessionForPhase } from "../tradinghours";
import { h, panel, panelHint, note, clear } from "../ui";

export { ticketBody } from "../ibkrticket";

export const TICKET_HELP =
  "Your own trades, into the book named me. Preview runs every check the order engine has and IBKR's what-if, and sends nothing; Send runs every check again and spends the Preview, so one Preview sends one order. Several orders a day in the same symbol and side are allowed in your own book, each with its own Preview and reference (the first me-day-symbol-side, then -2, -3, up to 50 a day); every check counts all of the day's orders and all working ones. When an earlier one of that symbol and side had no clear answer from IBKR, the Preview says so and Send waits for Send anyway ticked. Preview again for another order; the Books page shows it under the me book. Options and futures on the ticket: coming.";

export function ticket(
  root: HTMLElement,
  o: { gate?: (p: any, t: Ticket) => Promise<string | null>; sent?: () => void; previewed?: () => void; staled?: () => void; bare?: boolean } = {},
): TicketControl {
  const q = new URLSearchParams(location.search);
  const start = q.get("symbol") ?? "";
  const startSide = q.get("side") === "SELL" ? "SELL" : "BUY";
  const startShares = /^\d{1,7}$/.test(q.get("shares") ?? "") ? String(q.get("shares")) : "";
  const out = h("div", {});
  const { form, sendBtn, limitRow, typeSel, sizer } = ticketForm({ symbol: start, side: startSide, shares: startShares });
  const ctl = ticketControl({
    form,
    sendBtn,
    out,
    gate: o.gate,
    onPreview: o.previewed,
    onStale: o.staled,
    afterSent: async (s) => {
      if (s.sent && fromDraft != null) {
        await post(`/api/ticket/drafts/${fromDraft}/dismiss`, {});
        fromDraft = null;
        loadDrafts();
      }
      o.sent?.();
    },
  });

  const sessionSel = form.querySelector('select[name="session"]') as HTMLSelectElement | null;
  const mooOpt = typeSel.querySelector('option[value="moo"]') as HTMLOptionElement | null;
  let sessionManual = false;
  let lastAppliedPhase: string | null = null;
  let seenConnected = false;
  const syncAutoSession = (phaseRaw: string | null | undefined) => {
    if (!sessionSel || ctl.busy()) return;
    const p = String(phaseRaw ?? "").trim().toLowerCase();
    if (p !== "pre" && p !== "regular" && p !== "post" && p !== "night" && p !== "closed") return;
    if (p !== lastAppliedPhase) {
      lastAppliedPhase = p;
      sessionManual = false;
    }
    if (sessionManual) return;
    const want = workingOrderSessionForPhase(p, { supportsExtended: true, supportsOvernight: false });
    if (sessionSel.value !== want) {
      sessionSel.value = want;
      const ext = want === "extended";
      if (mooOpt) mooOpt.disabled = ext;
      if (ext && typeSel.value !== "limit") {
        typeSel.value = "limit";
        limitRow.hidden = false;
      }
    }
  };
  sessionSel?.addEventListener("change", () => {
    sessionManual = true;
  });
  if (typeof window !== "undefined") {
    const onClock = (e: Event) => {
      if (form.isConnected) seenConnected = true;
      else if (seenConnected) {
        window.removeEventListener("station:clock", onClock);
        return;
      }
      syncAutoSession((e as CustomEvent).detail?.phase);
    };
    window.addEventListener("station:clock", onClock);
  }
  syncAutoSession(getServerPhase());

  const drafts = h("div", {});
  let fromDraft: number | null = null;
  function fill(d: any) {
    if (ctl.busy()) return;
    fromDraft = d.id;
    (form.elements.namedItem("symbol") as HTMLInputElement).value = d.symbol;
    for (const r of form.querySelectorAll<HTMLInputElement>('input[name="side"]')) r.checked = r.value === d.side;
    (form.elements.namedItem("shares") as HTMLInputElement).value = String(d.shares);
    typeSel.value = d.order_type;
    limitRow.hidden = d.order_type !== "limit";
    (form.elements.namedItem("limit_price") as HTMLInputElement).value = d.limit_price != null ? String(d.limit_price) : "";
    sizer.useShares();
    ctl.stale();
    clear(out, note(`Filled in from Claude's ticket: ${draftWords(d)}. Check it, then Preview; nothing is sent until you tap Send.`, "info"));
  }
  async function loadDrafts() {
    const r = await get("/api/ticket/drafts");
    if (errorOf(r)) return;
    const list: any[] = r.data.drafts ?? [];
    const want = Number(new URLSearchParams(location.search).get("draft") ?? 0);
    const chosen = list.find((d) => d.id === want);
    if (chosen) fill(chosen);
    clear(
      drafts,
      list.length
        ? panel(
            "Prepared by Claude (not sent)",
            ...list.map((d) =>
              h(
                "div",
                { class: "item" },
                h("span", { class: "violet" }, draftWords(d)),
                h("span", { class: "violet small" }, d.note),
                h("button", { type: "button", onclick: () => fill(d) }, "Fill ticket"),
                h("button", { type: "button", class: "quiet", onclick: async () => { await post(`/api/ticket/drafts/${d.id}/dismiss`, {}); loadDrafts(); } }, "Dismiss"),
              ),
            ),
          )
        : null,
    );
  }

  // The page puts each in its own column.
  if (o.bare) clear(root, form, out, drafts);
  else clear(root, drafts, panelHint("Order ticket", TICKET_HELP, form), out);
  loadDrafts();
  return ctl;
}
