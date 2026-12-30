import { get, post, errorOf } from "./api";
import { money } from "./fmt";
import { h, num, note, clear, hint } from "./ui";
import { splitSources, citedText, sourcesBox } from "./sources";
import { chatCards } from "./botcard";

export const LIVE_MS = 400;

export function draftWords(d: any): string {
  const how = d.order_type === "limit" ? `limit $${Number(d.limit_price).toFixed(2)}` : "at the open";
  return `${d.side} ${d.shares} ${d.symbol} ${how}`;
}

export const GEAR_KEY = "claude.gear";

export function modelName(id?: string): string {
  const raw = String(id ?? "").trim();
  if (!raw) return "";
  if (raw.startsWith("groq:")) {
    const inner = raw.slice(5).replace(/^openai\//i, "");
    return `Groq ${inner.replace(/gpt-oss-/i, "GPT-OSS ").toUpperCase()}`.replace(/(\d+)B\b/i, "$1B");
  }
  if (raw.startsWith("ollama:")) {
    return `Ollama ${raw.slice(7)}`;
  }
  if (raw.startsWith("venice:")) {
    return `Venice ${raw.slice(7)}`;
  }
  if (raw.startsWith("gemini-")) {
    return raw
      .split("-")
      .map((p) => (p === "gemini" ? "Gemini" : p === "pro" ? "Pro" : p === "flash" ? "Flash" : p === "lite" ? "Lite" : p === "preview" ? "Preview" : p))
      .join(" ");
  }
  if (raw.startsWith("gpt-")) {
    return raw
      .replace(/^gpt-/, "GPT-")
      .replace(/-mini$/, " Mini")
      .replace(/-nano$/, " Nano")
      .replace(/-pro$/, " Pro")
      .replace(/-astra$/, " Astra")
      .replace(/-sol$/, " Sol")
      .replace(/-luna$/, " Luna")
      .replace(/-terra$/, " Terra");
  }
  if (/^o\d/.test(raw)) return raw;
  const parts = raw.replace(/^claude-/, "").split("-").filter((p) => p && !/^\d{8}$/.test(p));
  if (!parts.length) return "";
  const [family, ...ver] = parts;
  return `${family[0].toUpperCase()}${family.slice(1)}${ver.length ? ` ${ver.join(".")}` : ""}`;
}

type Used = {
  web_searches?: number;
  bigdata_credits?: number;
  bigdata_not_given?: number;
  bigdata_model_tokens?: number;
  bigdata_units?: number;
  bigdata_research_thousands?: number;
  bigdata_other?: number;
  browser_seconds?: number;
};
export function gearWords(m: { model?: string; cost_usd?: number } & Used): string {
  const c = typeof m.cost_usd === "number" ? m.cost_usd : null;
  const cost = c == null ? "—" : `$${c > 0 && c < 0.01 ? c.toFixed(3) : c.toFixed(2)}`;
  const n = (x: number, one: string, many: string) => `${x} ${x === 1 ? one : many}`;
  const mins = (m.browser_seconds ?? 0) / 60;
  return [
    cost,
    modelName(m.model),
    m.web_searches ? n(m.web_searches, "web search", "web searches") : "",
    m.bigdata_credits ? `${Number(m.bigdata_credits.toFixed(2))} Bigdata.com ${m.bigdata_credits === 1 ? "credit" : "credits"}` : "",
    m.bigdata_not_given ? `${n(m.bigdata_not_given, "Bigdata.com call", "Bigdata.com calls")}: cost not given by Bigdata` : "",
    m.bigdata_model_tokens ? `${Math.round(m.bigdata_model_tokens).toLocaleString("en-US")} research model tokens, not priced` : "",
    m.bigdata_units ? `${Number(m.bigdata_units.toFixed(2))} Bigdata.com query ${m.bigdata_units === 1 ? "unit" : "units"}` : "",
    m.bigdata_research_thousands ? `${Number(m.bigdata_research_thousands.toFixed(2))} thousand research tokens (before credits)` : "",
    m.bigdata_other ? `${Number(m.bigdata_other.toFixed(2))} Bigdata.com units of another kind` : "",
    mins > 0 ? `${Number(mins.toFixed(1))} browser ${mins === 1 ? "minute" : "minutes"}` : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

export function gearTag(m: { gear?: string; model?: string; cost_usd?: number } & Used): HTMLElement | null {
  if (!m.gear) return null;
  return h("span", { class: `gear ${m.gear}` }, m.gear.toUpperCase(), hint(gearWords(m), "this reply's cost"));
}

export function msgEl(m: { role: string; text: string; status?: string; detail?: string; gear?: string; model?: string; cost_usd?: number } & Used, tools: any[] = []): HTMLElement {
  const mine = m.role === "user";
  const { body, sources } = mine ? { body: m.text, sources: [] } : splitSources(m.text ?? "");
  return h(
    "div",
    { class: `cmsg ${mine ? "you" : "claude"}` },
    h("div", { class: mine ? "dim" : "violet who" }, mine ? "YOU" : "ASKJ", mine ? null : gearTag(m)),
    h("div", { class: mine ? "ctext sym" : "ctext violet" }, mine ? m.text : body ? citedText(body, sources, m.status === "writing") : m.status === "writing" ? "…" : ""),
    mine ? null : sourcesBox(sources),
    tools.length
      ? h("div", { class: "ctools dim" }, "used: ", ...tools.map((t: any, k: number) => h("span", { class: t.ok ? "" : "down" }, `${k ? ", " : ""}${t.tool}${t.ok ? "" : " (refused)"}`)))
      : null,
    m.status === "error" ? note(`Not finished: ${m.detail}`, "bad") : null,
    m.status === "stopped" ? note(m.detail ?? "Stopped.", "warn") : null,
    !mine && m.status === "done" && m.detail ? h("div", { class: "dim small answered" }, m.detail) : null,
  );
}

export function scanEl(scans: any[]): HTMLElement {
  return h(
    "div",
    { class: "cmsg scan" },
    h("div", {}, "SCAN · PROGRAM", hint(`Run by the program, not Claude, at no API cost. ${scans[0]?.words ?? ""}`, "the scan")),
    ...scans.map((s: any) =>
      h(
        "div",
        {},
        h("div", { class: "dim" }, `${String(s.scan).toUpperCase()} · ${s.of} · ${s.bar_scanned}`),
        s.hits.length
          ? h(
              "ul",
              { class: "next" },
              ...s.hits.map((x: any) =>
                h(
                  "li",
                  {},
                  h("span", { class: "sym" }, x.symbol),
                  " ",
                  x.pattern ? h("span", { class: x.bias === "bullish" ? "up" : x.bias === "bearish" ? "down" : "" }, `${x.bias === "bullish" ? "▲" : x.bias === "bearish" ? "▼" : "■"} ${x.pattern}`) : num(`volume ${x.rel_volume}x`, `${s.src}: volume over the average of the 10 sessions before`),
                  ` · ${x.zone} zone · `,
                  num(x.bar.date, `${s.src}; bar ${x.bar.date}: open ${x.bar.open}, high ${x.bar.high}, low ${x.bar.low}, close ${x.bar.close}, volume ${x.bar.volume}`),
                  x.rel_volume != null && x.pattern ? " · vol " : "",
                  x.rel_volume != null && x.pattern ? num(`${x.rel_volume}x`, `${s.src}: volume over the average of the 10 bars before`) : "",
                  x.in_position ? h("span", { class: "dim" }, " · in position") : null,
                ),
              ),
            )
          : h("p", { class: "dim" }, "No hits."),
        s.problems?.length ? h("p", { class: "warn small" }, `Not read: ${s.problems.join("; ")}`) : null,
      ),
    ),
  );
}

export interface ClaudeView {
  el: HTMLElement;
  strip: HTMLElement;
  /** `ready`: from a ready-made button, so never the answer to a bot's question. */
  ask: (text: string, ready?: boolean) => Promise<void>;
  scan: (target: string | null) => Promise<void>;
  refresh: () => Promise<void>;
  selectThread: (id: number) => Promise<void>;
  newThread: () => Promise<void>;
  onState: (cb: (data: any) => void) => void;
  setProviders: (data: any, onSaved?: (model: string) => void) => void;
}

export function introWidth(free: number): number | null {
  const w = Math.min(110, Math.floor((free * 110) / 127));
  return w >= 48 ? w : null;
}

export function claudeView(): ClaudeView {
  const spend = h("p", { class: "dim small cspend" });
  const newBtn = h("button", { type: "button", class: "mini" }, "NEW CHAT");
  const gearSel = h(
    "select",
    { "aria-label": "Gear", class: "gear-sel" },
    ...["auto", "quick", "deep"].map((g) => h("option", { value: g, selected: (localStorage.getItem(GEAR_KEY) ?? "auto") === g }, g.toUpperCase())),
  ) as HTMLSelectElement;
  gearSel.addEventListener("change", () => localStorage.setItem(GEAR_KEY, gearSel.value));
  const stopBtn = h("button", { type: "button", class: "mini", hidden: true }, "STOP") as HTMLButtonElement;
  stopBtn.addEventListener("click", () => post("/api/claude/stop", {}));
  const studioLink = h("a", { href: "/askj", "data-nav": "1", class: "mini askj-studio-link", title: "Open AskJ Studio" }, "STUDIO ↗");
  const strip = h("span", { class: "strip-extra" }, gearSel, stopBtn, studioLink, newBtn);
  const msgs = h("div", { class: "cmsgs", "aria-live": "polite" });
  const extra = h("div", {});
  const status = h("div", { "aria-live": "polite" });
  const cformBar = h("div", { class: "cform-bar", hidden: true });
  const input = h("textarea", { id: "ask", rows: "2", placeholder: "Ask anything · /help", maxlength: "4000" }) as HTMLTextAreaElement;
  const sendBtn = h("button", { type: "submit", class: "send" }, "SEND") as HTMLButtonElement;
  const form = h("form", { class: "cform" }, h("label", { for: "ask", class: "sr" }, "Ask ASKJ"), input, sendBtn) as HTMLFormElement;
  const foot = h("p", { class: "dim small" });
  const warm = h("p", { class: "dim small cwarm" });
  const logo = h("img", { src: "/askj-logo.svg", alt: "AskJ", width: "110", height: "127" }) as HTMLImageElement;
  const intro = h("div", { class: "cintro" }, logo);
  const el = h("div", { class: "cview" }, intro, msgs, extra, status, cformBar, form, h("div", { class: "cfoot" }, spend, foot, warm));
  let writing = false;
  let liveEl: HTMLElement | null = null;
  let watched: HTMLElement | null = null;
  let activeConv: number | null = null;
  let budgetWarnDismissed = false;
  let stateCb: ((data: any) => void) | null = null;
  let provData: any = null;
  let provSavedCb: ((model: string) => void) | null = null;

  async function switchQuickModel(nextModel: string) {
    const s = provData?.settings ?? {};
    const res = await post("/api/setup/claude", {
      quick_model: nextModel,
      quick_effort: String(s.quick_effort ?? "low"),
      deep_model: String(s.deep_model ?? "gemini-3-flash-preview"),
      deep_effort: String(s.deep_effort ?? "medium"),
      live_model: String(s.live_model ?? "gemini-3.5-flash-lite"),
      auto_fallback: s.auto_fallback !== false,
      lean_mode: Boolean(s.lean_mode),
      pack_tokens: Number(s.pack_tokens ?? 4000),
      keep_warm_minutes: Number(s.keep_warm_minutes ?? 0),
      daily_budget: Number(s.daily_budget ?? 0.5),
      daily_limit: Number(s.daily_limit ?? 1.0),
      monthly_credit: Number(s.monthly_credit ?? 200),
    });
    const err = errorOf(res);
    if (err) {
      clear(status, note(err, "bad"));
      return;
    }
    if (provData?.settings) provData.settings.quick_model = nextModel;
    paintComposerBar();
    provSavedCb?.(nextModel);
    void refresh();
  }

  function paintComposerBar() {
    const models: string[] = Array.isArray(provData?.models) ? provData.models : [];
    const favs: string[] = Array.isArray(provData?.favorites) ? provData.favorites : [];
    const cur = String(provData?.settings?.quick_model ?? "");
    if (!models.length && !favs.length) {
      cformBar.hidden = true;
      clear(cformBar);
      return;
    }
    cformBar.hidden = false;
    const allOpts = [...new Set([...(cur ? [cur] : []), ...favs, ...models])];
    const sel = h(
      "select",
      { class: "cform-model-sel", "aria-label": "Quick model switcher", title: "1-click switch active QUICK model" },
      ...allOpts.map((m) => h("option", { value: m, selected: m === cur }, `${favs.includes(m) ? "★ " : ""}${modelName(m) || m}`)),
    ) as HTMLSelectElement;
    if (allOpts.includes(cur)) sel.value = cur;
    sel.addEventListener("change", () => void switchQuickModel(sel.value));
    const favPills = favs.slice(0, 6).map((m) =>
      h(
        "button",
        {
          type: "button",
          class: `mini cform-fav-pill${m === cur ? " active" : ""}`,
          title: `Switch QUICK to ${m}`,
          onclick: () => void switchQuickModel(m),
        },
        `★ ${modelName(m) || m}`,
      ),
    );
    clear(cformBar, h("span", { class: "label cform-bar-lbl" }, "Model"), sel, ...favPills);
  }

  function fitIntro() {
    if (!el.classList.contains("empty")) return;
    const pane = (el.closest(".wp-body") as HTMLElement | null) ?? el.parentElement;
    if (!pane || !pane.clientHeight) return;
    if (watched !== pane && typeof ResizeObserver !== "undefined") {
      watched = pane;
      const o = new ResizeObserver(() => fitIntro());
      for (const x of [pane, form, status]) o.observe(x);
    }
    const px = (v: string) => parseFloat(v) || 0;
    const gap = px(getComputedStyle(el).rowGap);
    const ps = getComputedStyle(pane);
    const shown = ([...el.children] as HTMLElement[]).filter((c) => c !== intro && c.offsetHeight > 0);
    const used = shown.reduce((a, c) => {
      const cs = getComputedStyle(c);
      return a + c.offsetHeight + px(cs.marginTop) + px(cs.marginBottom) + gap;
    }, 0);
    let w = introWidth(pane.clientHeight - px(ps.paddingTop) - px(ps.paddingBottom) - used);
    intro.hidden = w === null;
    if (w !== null) logo.style.width = `${w}px`;
    while (w !== null && pane.scrollHeight > pane.clientHeight) {
      w = w - 8 >= 48 ? w - 8 : null;
      intro.hidden = w === null;
      if (w !== null) logo.style.width = `${w}px`;
    }
    pane.scrollTop = 0;
  }

  function scrollEnd() {
    if (el.classList.contains("empty")) return fitIntro();
    msgs.scrollTop = msgs.scrollHeight;
    const body = el.closest(".wp-body") as HTMLElement | null;
    if (body) body.scrollTop = body.scrollHeight;
  }

  const cards = chatCards(msgs, (change) => {
    const box = el.closest(".wp-body") ?? msgs;
    const atEnd = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
    change();
    if (atEnd) scrollEnd();
  });

  async function refresh() {
    const q = activeConv !== null ? `?conversation=${encodeURIComponent(String(activeConv))}` : "";
    const r = await get(`/api/claude${q}`);
    const err = errorOf(r);
    if (err) return clear(status, note(err, "bad"));
    const d = r.data;
    if (typeof d.conversation === "number") activeConv = d.conversation;
    const pct = Number(d.budget_pct ?? 0);
    clear(spend, num(d.budget_line ?? `TODAY ${money(d.spent_today)} OF ${money(d.cap)}`, d.spent_src, d.cap_reached || pct >= 100 ? "down" : pct >= 80 ? "warn" : ""));
    const calls: any[] = d.tool_calls ?? [];
    const typing = cards.typing();
    const answers = new Map<number, HTMLElement>();
    clear(
      msgs,
      ...(d.messages ?? []).map((m: any) => {
        const mine = m.role !== "assistant";
        const said = msgEl(m, mine ? [] : calls.filter((c) => c.message_id === m.id).map((c) => ({ tool: c.tool, ok: c.ok === 1 || c.ok === true })));
        if (!mine) answers.set(m.id, said);
        return said;
      }),
    );
    cards.drawn(answers, typing);
    liveEl = null;
    el.classList.toggle("empty", !(d.messages ?? []).length && !(d.live && !d.live.done));
    clear(
      extra,
      (d.drafts ?? []).length
        ? h(
            "div",
            { class: "drafts" },
            h("div", { class: "violet" }, "PREPARED BY CLAUDE · NOT SENT", hint("Draft tickets only; review, preview and send yourself.", "prepared tickets")),
            ...d.drafts.map((x: any) =>
              h(
                "div",
                { class: "draft-row" },
                h("span", { class: "violet" }, draftWords(x)),
                " ",
                h("a", { href: `/ticket?draft=${x.id}`, "data-nav": "1" }, "CHECK TICKET →"),
                " ",
                h(
                  "button",
                  {
                    type: "button",
                    class: "mini draft-dismiss",
                    "aria-label": `Dismiss draft ${x.symbol}`,
                    onclick: async () => {
                      const dr = await post(`/api/ticket/drafts/${x.id}/dismiss`, {});
                      const derr = errorOf(dr);
                      if (derr) return clear(status, note(derr, "bad"));
                      void refresh();
                    },
                  },
                  "Dismiss",
                ),
              ),
            ),
          )
        : null,
    );
    const softWarn =
      !d.cap_reached && Number(d.budget_pct ?? 0) >= 50 && !budgetWarnDismissed
        ? h(
            "div",
            { class: "cbudget-warn" },
            note(`${Math.floor(Number(d.budget_pct))}% of today's budget used; ASKJ keeps working up to the ${money(d.cap)} limit.`, Number(d.budget_pct) >= 80 ? "warn" : "info"),
            h(
              "button",
              {
                type: "button",
                class: "mini cbudget-x",
                "aria-label": "Dismiss budget warning",
                title: "Dismiss for this session",
                onclick: (ev: Event) => {
                  budgetWarnDismissed = true;
                  (ev.currentTarget as HTMLElement)?.closest(".cbudget-warn")?.remove();
                },
              },
              "×",
            ),
          )
        : null;
    clear(
      status,
      !d.ready ? note(d.not_ready_words, "warn") : null,
      d.cap_reached ? note(`Daily limit reached (${money(d.spent_today)} of ${money(d.cap)}).`, "warn") : softWarn,
    );
    sendBtn.disabled = !d.ready || d.cap_reached || writing;
    clear(foot, hint(`/help: the commands. /rules: the rules. AUTO picks QUICK (${modelName(d.gears?.quick?.model)}) or DEEP (${modelName(d.gears?.deep?.model)}). Writes lists, drawings, watches; Ideas, a proposal to a bot and a ticket for you wait for you. Never sends orders.`, "ASKJ"));
    clear(
      warm,
      d.warm_line ? num(d.warm_line, d.warm_src) : null,
      d.warm_line
        ? hint(`Keeps context cached for ${d.keep_warm_minutes} min after an answer (refreshes count in daily spend). QUICK and DEEP keep separate caches.`, "keeping the context ready")
        : null,
    );
    stateCb?.(d);
    if (d.live && !d.live.done) follow();
    scrollEnd();
  }

  async function follow() {
    if (writing) return;
    writing = true;
    sendBtn.disabled = true;
    stopBtn.hidden = false;
    try {
      for (;;) {
        await new Promise((r) => setTimeout(r, LIVE_MS));
        if (!el.isConnected) return;
        if (document.hidden) continue;
        const r = await get("/api/claude/live");
        if (errorOf(r)) continue;
        const l = r.data.live;
        if (!l) break;
        const m = msgEl({ role: "assistant", text: l.text, status: l.done ? l.status : "writing", detail: l.detail, gear: l.gear, model: l.model, cost_usd: l.cost_usd, web_searches: l.web_searches, bigdata_credits: l.bigdata_credits, bigdata_not_given: l.bigdata_not_given, bigdata_model_tokens: l.bigdata_model_tokens, bigdata_units: l.bigdata_units, bigdata_research_thousands: l.bigdata_research_thousands, bigdata_other: l.bigdata_other, browser_seconds: l.browser_seconds }, l.tools ?? []);
        if (!l.done && l.progress) m.append(h("div", { class: "dim small progress" }, String(l.progress)));
        if (liveEl) liveEl.replaceWith(m);
        else msgs.append(m);
        liveEl = m;
        scrollEnd();
        if (l.done) break;
      }
    } finally {
      writing = false;
      stopBtn.hidden = true;
    }
    await refresh();
  }

  async function ask(text: string, ready = false) {
    const t = text.trim();
    if (!t || writing) return;
    clear(status);
    const body: Record<string, unknown> = { text: t, gear: gearSel.value };
    if (activeConv !== null) body.conversation = activeConv;
    if (ready) body.ready_made = true;
    const r = await post("/api/claude/send", body);
    const err = errorOf(r);
    if (err) return clear(status, note(err, r.status === 429 ? "warn" : "bad"));
    if (typeof r.data?.conversation === "number") activeConv = r.data.conversation;
    input.value = "";
    el.classList.remove("empty");
    msgs.append(msgEl({ role: "user", text: t }));
    liveEl = null;
    scrollEnd();
    follow();
  }

  async function selectThread(id: number) {
    activeConv = id;
    await refresh();
  }

  async function newThread() {
    const r = await post("/api/claude/new", {});
    const err = errorOf(r);
    if (err) return clear(status, note(err, "bad"));
    if (typeof r.data?.conversation === "number") activeConv = r.data.conversation;
    await refresh();
  }

  async function scan(target: string | null) {
    const q = target ? `?target=${encodeURIComponent(target)}` : "";
    const wait = h("p", { class: "dim" }, `Scanning ${target ?? "the first watchlist"}…`);
    extra.append(wait);
    const r = await get(`/api/scan${q}`);
    wait.remove();
    const err = errorOf(r);
    if (err) return extra.append(note(err, "bad"));
    el.classList.remove("empty");
    extra.append(scanEl(r.data.scans ?? []));
    scrollEnd();
  }

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    ask(input.value);
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      ask(input.value);
    }
  });
  newBtn.addEventListener("click", () => {
    void newThread();
  });
  return {
    el,
    strip,
    ask,
    scan,
    refresh,
    selectThread,
    newThread,
    onState: (cb) => {
      stateCb = cb;
    },
    setProviders: (data, onSaved) => {
      provData = data;
      provSavedCb = onSaved ?? null;
      paintComposerBar();
    },
  };
}
