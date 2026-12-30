import { get, post, errorOf } from "../api";
import { h, num, note, clear, panelHint, panel } from "../ui";
import { nyTime } from "../fmt";
import { linkOk } from "../news";

function go(path: string) {
  history.pushState(null, "", path);
  window.dispatchEvent(new PopStateEvent("popstate"));
}

export function watchForm(onDone: () => void, preset: any = {}): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const kind = h("select", { name: "kind", "aria-label": "Kind" }, ...["price", "news", "scan"].map((k) => h("option", { value: k, selected: k === (preset.kind ?? "price") }, k.toUpperCase()))) as HTMLSelectElement;
  const symbol = h("input", { name: "symbol", placeholder: "GLDM", value: preset.symbol ?? "", "aria-label": "Symbol", autocapitalize: "characters" }) as HTMLInputElement;
  const cond = h("select", { name: "cond", "aria-label": "Above or below" }, h("option", { value: "below" }, "below"), h("option", { value: "above" }, "above")) as HTMLSelectElement;
  const level = h("input", { name: "level", type: "number", step: "0.01", inputmode: "decimal", placeholder: "71.00", "aria-label": "Level" }) as HTMLInputElement;
  const condition = h("input", { name: "condition", placeholder: "gold news turns negative", "aria-label": "Condition in plain words", maxlength: "300" }) as HTMLInputElement;
  const gSym = h("input", { name: "guard_symbol", placeholder: "GLDM", "aria-label": "Only while symbol", autocapitalize: "characters" }) as HTMLInputElement;
  const gCond = h("select", { name: "guard_cond", "aria-label": "Guard above or below" }, h("option", { value: "below" }, "under"), h("option", { value: "above" }, "over")) as HTMLSelectElement;
  const gLevel = h("input", { name: "guard_level", type: "number", step: "0.01", inputmode: "decimal", placeholder: "level", "aria-label": "Guard level" }) as HTMLInputElement;
  const target = h("input", { name: "target", placeholder: "Bot 1", "aria-label": "Watchlist" }) as HTMLInputElement;
  const scan = h("select", { name: "scan", "aria-label": "Scan" }, h("option", { value: "candles" }, "candles"), h("option", { value: "volume" }, "volume")) as HTMLSelectElement;
  const when = h("select", { name: "when", "aria-label": "When" }, h("option", { value: "after_close" }, "after the close"), h("option", { value: "before_open" }, "before the open")) as HTMLSelectElement;
  const action = h("select", { name: "action", "aria-label": "When it fires" }, h("option", { value: "notify" }, "tell me"), h("option", { value: "ticket" }, "prepare a ticket for me"), h("option", { value: "act", disabled: true }, "act (coming)")) as HTMLSelectElement;
  const side = h("select", { "aria-label": "Ticket side" }, h("option", { value: "SELL" }, "SELL"), h("option", { value: "BUY" }, "BUY")) as HTMLSelectElement;
  const shares = h("input", { type: "number", min: "1", step: "1", placeholder: "shares", "aria-label": "Ticket shares" }) as HTMLInputElement;
  const days = h("input", { type: "number", min: "1", max: "365", value: "30", "aria-label": "Days it runs" }) as HTMLInputElement;
  const rows: Record<string, HTMLElement> = {
    price: h("div", {}, h("label", { class: "row" }, "Symbol ", symbol), h("label", { class: "row" }, "Crosses ", cond, " ", level)),
    news: h("div", {}, h("label", { class: "row" }, "When ", condition), h("label", { class: "row" }, "Only while ", gSym, " is ", gCond, " ", gLevel)),
    scan: h("div", {}, h("label", { class: "row" }, "Scan ", scan, " of ", target, " ", when)),
  };
  const ticketRow = h("label", { class: "row", hidden: true }, "Ticket ", side, " ", shares, " moo");
  const body = h("div", {});
  const paint = () => {
    clear(body, rows[kind.value]);
    ticketRow.hidden = action.value !== "ticket";
  };
  kind.addEventListener("change", paint);
  action.addEventListener("change", paint);
  paint();
  const form = h("form", { class: "ticket" }, h("label", { class: "row" }, "Watch ", kind), body, h("label", { class: "row" }, "Then ", action), ticketRow, h("label", { class: "row" }, "Days ", days), h("button", { type: "submit", class: "primary" }, "Make the watch"), msg) as HTMLFormElement;
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const b: any = { kind: kind.value, action: action.value, days: Number(days.value) };
    if (kind.value === "price") Object.assign(b, { symbol: symbol.value.trim().toUpperCase(), cond: cond.value, level: Number(level.value) });
    if (kind.value === "news") {
      b.condition = condition.value;
      if (gSym.value.trim() && gLevel.value) b.guard = { symbol: gSym.value.trim().toUpperCase(), cond: gCond.value, level: Number(gLevel.value) };
    }
    if (kind.value === "scan") Object.assign(b, { scan: scan.value, target: target.value, when: when.value });
    if (action.value === "ticket") Object.assign(b, { symbol: b.symbol ?? symbol.value.trim().toUpperCase(), ticket: { side: side.value, shares: Number(shares.value), order_type: "moo" } });
    const r = await post("/api/watches", b);
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    clear(msg, note(`Watch ${r.data.id}: ${r.data.label}`, "good"));
    onDone();
  });
  return form;
}

export function positionAlertsPanel(alerts: any[]): HTMLElement | null {
  if (!Array.isArray(alerts) || !alerts.length) return null;
  return panelHint(
    "Open-position + watchlist alerts (notify only)",
    "Exit cues, SEC offering/warrant alerts, and overnight band warnings (unverified: check the exchange rule). Notify only; never sends orders.",
    h(
      "ul",
      { class: "small pos-alerts" },
      ...alerts.map((a) =>
        h(
          "li",
          { "data-kind": String(a.kind ?? "") },
          h("strong", {}, String(a.symbol ?? "")),
          a.books ? h("span", { class: "dim" }, ` (${a.books})`) : null,
          " · ",
          h("span", { class: a.kind === "offering" ? "bad" : "warn" }, String(a.words ?? a.kind ?? "")),
          typeof a.price === "number" ? ` at $${a.price.toFixed(2)}` : "",
          " · ",
          num(String(a.detail ?? ""), a.src),
          linkOk(a.link) ? h("span", {}, " · ", h("a", { href: a.link, target: "_blank", rel: "noopener noreferrer" }, `SEC ${String(a.form ?? "filing")} ↗`)) : null,
          " ",
          h("span", { class: "dim" }, nyTime(a.at)),
        ),
      ),
    ),
  );
}

export async function watchesPage(root: HTMLElement) {
  const sym = (new URLSearchParams(location.search).get("symbol") ?? "").toUpperCase();
  const posAlerts = h("div", {});
  const list = h("div", {});
  const load = async () => {
    const r = await get("/api/watches");
    const err = errorOf(r);
    if (err) return clear(list, note(err, "bad"));
    const pa = positionAlertsPanel(r.data.position_alerts ?? []);
    clear(posAlerts, pa ?? "");
    const ws: any[] = r.data.watches ?? [];
    if (!ws.length) return clear(list, h("p", { class: "dim" }, "No watches."));
    clear(
      list,
      ...ws.map(({ watch: w, events, src }: any) => {
        const mute = h("button", { type: "button" }, w.muted ? "Unmute" : "Mute");
        mute.addEventListener("click", async () => {
          await post(`/api/watches/${w.id}/mute`, { muted: !w.muted });
          load();
        });
        const del = h("button", { type: "button", class: "bad" }, "Delete");
        del.addEventListener("click", async () => {
          await post(`/api/watches/${w.id}/delete`, {});
          load();
        });
        return h(
          "div",
          { class: "watch-card" },
          h("div", {}, num(`#${w.id}`, src), " ", h("strong", {}, w.label), " ", h("span", { class: `chip${w.owner === "jeszie" ? "" : " other"}` }, w.owner === "claude" ? "ASKJ" : "you"), w.muted ? h("span", { class: "dim" }, " muted") : null),
          h("div", { class: w.state === "cannot check" ? "warn small" : "dim small" }, `${w.state}${w.state_detail ? `: ${w.state_detail}` : ""} · ${w.action === "ticket" ? "prepares a ticket" : "tells you"} · until ${nyTime(w.expires_at)} · cooldown ${w.cooldown_mins} min`),
          h("div", { class: "actions" }, mute, del),
          h(
            "details",
            {},
            h("summary", {}, `History (${events.length})`),
            h("ul", { class: "small" }, ...events.map((e: any) => h("li", {}, `${nyTime(e.at)} ${e.what}${e.seen ? ` · seen: ${e.seen}` : ""}${e.why ? ` · ${e.why}` : ""}`))),
          ),
        );
      }),
    );
  };
  clear(root, posAlerts, panelHint("Watches", "Checked every 5 min on fresh data (paused 8:20–9:35 am). Alerts or prepares a draft ticket; never sends orders.", list), panel("New watch", watchForm(load, /^[A-Z0-9.\-]{1,12}$/.test(sym) ? { kind: "price", symbol: sym } : {})));
  load();
}

export async function ideasPage(root: HTMLElement) {
  const box = h("div", {});
  const load = async () => {
    const r = await get("/api/ideas");
    const err = errorOf(r);
    if (err) return clear(box, note(err, "bad"));
    const ideas: any[] = r.data.ideas ?? [];
    if (!ideas.length) return clear(box, h("p", { class: "dim" }, "Nothing in Ideas."));
    clear(
      box,
      ...ideas.map((i: any) => {
        const ev = (() => {
          try {
            return JSON.parse(i.evidence ?? "{}");
          } catch {
            return {};
          }
        })();
        const open = i.symbol ? h("button", { type: "button", onclick: () => (localStorage.setItem("ws.symbol", i.symbol), go(`/?symbol=${encodeURIComponent(i.symbol)}`)) }, "Open chart") : null;
        const ticket = i.symbol ? h("button", { type: "button", onclick: () => go(`/ticket?symbol=${encodeURIComponent(i.symbol)}`) }, "Prepare ticket") : null;
        const watch = h("button", { type: "button", onclick: () => go(`/watches${i.symbol ? `?symbol=${encodeURIComponent(i.symbol)}` : ""}`) }, "Make a watch");
        const confirm = i.kind === "instruction" && i.status === "new" ? h("button", { type: "button", class: "primary" }, "Confirm") : null;
        confirm?.addEventListener("click", async () => {
          const live = confirm.textContent === "Confirm LIVE";
          const res = await post(`/api/ideas/${i.id}/confirm`, live ? { live: true } : {});
          const e2 = errorOf(res);
          if (e2) return box.prepend(note(e2, "bad"));
          if (res.data.ask_live) {
            confirm.textContent = "Confirm LIVE";
            confirm.classList.add("bad");
            return confirm.before(note(res.data.words, "warn"));
          }
          load();
        });
        const dismiss = i.status === "new" ? h("button", { type: "button" }, "Dismiss") : null;
        dismiss?.addEventListener("click", async () => {
          await post(`/api/ideas/${i.id}/dismiss`, {});
          load();
        });
        const who = i.kind === "look" ? "Bigdata look" : i.kind === "research" || i.kind === "report" ? "Research desk" : i.source === "claude" ? (i.kind === "instruction" ? "ASKJ's proposal" : "ASKJ's own idea") : i.source;
        const headlines: any[] = ev.headlines ?? [];
        const hits: any[] = ev.hits ?? [];
        return h(
          "div",
          { class: `idea-card${i.status === "new" ? "" : " dim"}` },
          h("div", {}, h("span", { class: `chip${i.source === "claude" ? " other" : ""}` }, who), " ", h("strong", {}, i.title), " ", h("span", { class: "dim small" }, nyTime(i.created_at))),
          i.why ? h("div", { class: i.source === "claude" ? "violet" : "" }, i.why) : null,
          headlines.length ? h("ul", { class: "small" }, ...headlines.slice(0, 5).map((x) => h("li", {}, `${x.source ?? ""}: ${x.headline ?? ""}`))) : null,
          hits.length ? h("ul", { class: "small" }, ...hits.slice(0, 8).map((x) => h("li", {}, `${x.symbol ?? ""} ${x.pattern ?? `volume ${x.rel_volume}x`} (${x.bar?.date ?? ""})`))) : null,
          ev.seen ? h("div", { class: "small dim" }, String(ev.seen)) : null,
          i.status === "new" ? h("div", { class: "actions" }, confirm, open, ticket, watch, dismiss) : h("div", { class: "dim small" }, i.status),
        );
      }),
    );
  };
  clear(root, panelHint("Ideas for you", "Findings from scans, watches and ASKJ. Nothing here acts without your confirmation.", box));
  load();
}
