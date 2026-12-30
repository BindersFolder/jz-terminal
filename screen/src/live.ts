import { get, post, errorOf } from "./api";
import { h, clear, note, num } from "./ui";
import { loginBox } from "./logins";

let badgeTimer: ReturnType<typeof setInterval> | undefined;

export function liveBadge(): HTMLElement {
  const host = h("span", { class: "live-badge", "aria-live": "polite" });
  const draw = async () => {
    const r = await get("/api/live");
    if (r.status !== 200) return clear(host);
    const s = r.data;
    const live = Object.entries(s.modes ?? {}).filter(([, m]: any) => m.mode === "live").map(([n]) => n);
    const marks = s.marks_problem ? h("span", { class: "mode live" }, num(`LIVE MODES: ${s.marks_problem}`, s.marks_src)) : null;
    if (!s.holds_login && !live.length) return clear(host, marks);
    const release = h("button", { type: "button", class: "quiet" }, "RELEASE LOGIN NOW");
    release.addEventListener("click", async () => {
      release.setAttribute("disabled", "");
      await post("/api/live/release", {});
      draw();
    });
    clear(
      host,
      marks,
      live.length ? h("span", { class: "mode live" }, `LIVE ${live.join(" ")}`) : null,
      " ",
      s.holds_login ? num("● HOLDS IBKR LOGIN", s.gateway_src) : h("span", { class: "dim" }, "login free"),
      " ",
      s.holds_login ? release : null,
    );
  };
  draw();
  if (badgeTimer) clearInterval(badgeTimer);
  badgeTimer = setInterval(() => host.isConnected && !document.hidden && draw(), 30000);
  return host;
}

export function liveForm(done: () => void): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const user = h("input", { type: "text", name: "ts-live-u", autocomplete: "off", autocapitalize: "none", spellcheck: "false", "aria-label": "IBKR username" }) as HTMLInputElement;
  const pass = h("input", { type: "password", name: "ts-live-p", autocomplete: "new-password", spellcheck: "false", "aria-label": "IBKR password" }) as HTMLInputElement;
  const save = h("button", { type: "submit", class: "primary" }, "Save login");
  const f = h(
    "form",
    { class: "ticket live-form", autocomplete: "off" },
    h("label", { class: "row" }, "IBKR username ", user),
    h("label", { class: "row" }, "Password ", pass),
    save,
    msg,
  );
  const wipe = () => {
    user.value = "";
    pass.value = "";
  };
  window.addEventListener("pagehide", wipe, { once: true });
  f.addEventListener("submit", async (e) => {
    e.preventDefault();
    const body = { username: user.value.trim(), password: pass.value };
    wipe();
    const r = await post("/api/live/login", body);
    body.password = "";
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    clear(f, note("Login kept.", "good"));
    done();
  });
  return f;
}

export function switchingLine(name: string, sw: any, done: (words: string) => void): HTMLElement {
  const box = h("div", { class: "switching", "aria-live": "polite" });
  const cancel = h("button", { type: "button", class: "quiet" }, "Cancel switch");
  cancel.addEventListener("click", async () => {
    cancel.setAttribute("disabled", "");
    const r = await post("/api/strategies/switch-cancel", { strategy: name });
    const err = errorOf(r);
    if (err) return clear(box, note(err, "bad"));
    done(`${r.data.words}.`);
  });
  clear(box, h("p", { class: "note warn" }, num(`${sw.words}.`, sw.src)), sw.detail ? h("div", { class: "small" }, `Waiting on: ${sw.detail}`) : null, cancel);
  return box;
}

export function modeSwitch(name: string, mode: string, src: string, loginSet: boolean, switching?: any, notTaken = false, o: { who?: string; done?: (words: string) => void; starting?: () => void; loginAt?: string } = {}): HTMLElement {
  let sw = switching;
  const box = h("div", { class: "mode-switch" });
  const msg = h("div", { "aria-live": "polite" });
  const set = async (to: string, confirm?: string) => {
    o.starting?.();
    const body: any = { strategy: name, mode: to };
    if (confirm) body.confirm = confirm;
    const r = await post("/api/strategies/mode", body);
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    if (r.data.need_login) return clear(msg, o.loginAt ? h("a", { class: "button", href: o.loginAt, "data-nav": "1" }, "Set live login") : liveForm(() => set(to)));
    const lines = (r.data.preview ?? []).map((t: string) => h("li", {}, t));
    if (!r.data.saved) {
      const ok = h("button", { type: "button", class: to === "live" ? "live" : "primary" }, `CONFIRM ${o.who ? `${o.who} ` : ""}${to.toUpperCase()}`);
      ok.addEventListener("click", () => set(to, r.data.confirm));
      const no = h("button", { type: "button", class: "quiet" }, "Cancel");
      no.addEventListener("click", () => clear(msg));
      return clear(
        msg,
        r.data.changed ? note("Changed since you looked: read again.", "warn") : null,
        num("Before it takes effect", r.data.src),
        h("ul", { class: "small" }, ...lines),
        ok,
        no,
      );
    }
    clear(msg, note(`${r.data.words}.`, "good"), h("ul", { class: "small dim" }, ...lines));
    if (r.data.switching) {
      sw = r.data.switching;
      draw(mode);
    } else draw(to);
    o.done?.(`${r.data.words}.`);
  };
  const draw = (m: string) => {
    const paper = h("button", { type: "button", "aria-pressed": m === "paper" ? "true" : "false" }, "PAPER");
    const live = h("button", { type: "button", class: m === "live" ? "live" : "", "aria-pressed": m === "live" ? "true" : "false" }, "LIVE");
    paper.addEventListener("click", () => (m !== "paper" || notTaken) && set("paper"));
    live.addEventListener("click", () => m !== "live" && set("live"));
    clear(box, num("Mode", src), " ", paper, live, sw ? switchingLine(name, sw, (words) => { sw = undefined; draw(m); clear(msg, note(words, "good")); }) : null, msg);
  };
  draw(mode);
  void loginSet;
  return box;
}

export async function livePanel(host: HTMLElement) {
  const r = await get("/api/live");
  if (r.status !== 200) return clear(host, note(errorOf(r) ?? "", "bad"));
  const s = r.data;
  const msg = h("div", { "aria-live": "polite" });
  const change = h("button", { type: "button" }, s.login_set ? "Change login" : "Set live login");
  change.addEventListener("click", () => clear(msg, liveForm(() => livePanel(host))));
  const box = loginBox(s.login, {
    form: h("div", { class: "row" }, change),
    more: h(
      "details",
      { class: "small" },
      h("summary", {}, "?"),
      "CONNECTED locks the login until DISCONNECT (requires screen password; refused while live books are active or unsettled).",
    ),
    done: () => livePanel(host),
  });
  const retry = h("button", { type: "button" }, "Allow live login");
  retry.addEventListener("click", async () => {
    const x = await post("/api/live/retry", {});
    clear(msg, note(errorOf(x) ?? "Allowed: the live Gateway logs in at the next live window or your live ticket. Approve on your phone.", errorOf(x) ? "bad" : "good"));
  });
  clear(
    host,
    h(
      "div",
      { class: "fields" },
      h("span", {}, "Live login ", num(s.login_set ? "set" : "not set", s.login_src)),
      h("span", {}, " · Live Gateway ", num(s.gateway ?? "never started", s.gateway_src, s.gateway === "failed" ? "bad" : "")),
      s.account ? h("span", {}, " · ", num(s.account, s.account_src)) : null,
      s.words ? h("span", { class: "dim" }, ` · ${s.words}`) : null,
    ),
    box,
    s.gateway === "failed" || s.gateway === "started" ? h("div", { class: "row" }, retry) : null,
    preflightLine(s),
    s.marks_problem ? note(`LIVE MODES: ${s.marks_problem}.`, "bad") : null,
    ...(s.halts ?? []).map((x: any) => haltLine(x, msg)),
    ...(s.differs ?? []).map((x: any) => haltLine(x, msg)),
    (s.halts ?? []).length || (s.differs ?? []).length ? h("a", { href: "/books#reconcile", class: "button" }, "Reconcile") : null,
    ...(s.books ?? []).map((b: any) =>
      h(
        "div",
        { class: "fields" },
        num(`${b.strategy} live`, b.src),
        ` $${Number(b.money).toFixed(2)} · cash $${Number(b.cash).toFixed(2)}`,
        b.positions.length ? ` · ${b.positions.join(", ")}` : "",
      ),
    ),
    msg,
  );
}

export function haltLine(x: any, msg: HTMLElement): HTMLElement {
  const what = x.alerts ? "difference" : "halt";
  const row = h(
    "div",
    {},
    note(`${x.alerts ? "LIVE DIFFERS" : "LIVE HALT"} ${x.strategy}: ${x.detail}${x.symbol ? ` · My trade: your own ${x.symbol} takes the gap and clears this ${what}` : ""}`, "bad"),
  );
  if (!x.symbol) return row;
  const mine = h("button", { type: "button", "aria-label": `My trade: clear the ${x.strategy} ${x.symbol} ${what}` }, "My trade");
  mine.addEventListener("click", async () => {
    mine.setAttribute("disabled", "");
    const r = await post("/api/live/own-trade", { strategy: x.strategy, symbol: x.symbol });
    const err = errorOf(r);
    clear(msg, err ? note(err, "bad") : note(`${r.data.words}`, "good"));
  });
  row.appendChild(mine);
  return row;
}

function preflightLine(s: any): HTMLElement | null {
  const checks: any[] = s.preflight ?? [];
  if (!checks.length || !s.login_set) return null;
  const bad = checks.filter((c) => !c.ok);
  const more = h("details", { class: "small" }, h("summary", {}, "?"),
    h("ul", {}, ...checks.map((c) => h("li", { class: c.ok ? "" : "bad" }, `${c.ok ? "ok" : "NOT"} ${c.words}`))),
    h("p", { class: "dim" }, "Not provable without your login:"),
    h("ul", { class: "dim" }, ...(s.unproven ?? []).map((w: string) => h("li", {}, w))),
  );
  return h("div", { class: "fields" }, num(`Live start check: ${checks.length - bad.length} of ${checks.length} ok`, s.preflight_src), " ", more);
}
