import { get, post, errorOf } from "../api";
import { passwordProblem } from "../validate";
import { money, nyTime } from "../fmt";
import { h, hint, num, panel, panelHint, note, field, clear } from "../ui";
import { schwabPanel } from "./schwab";
import { moomooPanel } from "../moomoo";
import { moomooTradePanel } from "../moomootrade";
import { schwabTradingPanel } from "./schwabticket";
import { loginBox, type Login } from "../logins";
import { inMacApp, keysKept, makeKey, passkeysHere, signInButtons, whyNot } from "../keys";
import { failing, isOutside, moomooNewsCard, newsSwitches, notUsed, secCard, switchButton, vendorCard, type Switches } from "./setupcards";
import { setupTabs } from "./setuptabs";
import { textSizePanel } from "../textsize";
import { tonePanel } from "../theme";
import { hotkeysPanel } from "../hotkeys";
import { loginMark, setupPick, type Mark } from "./setuppick";
import { scannerPanel } from "./scanner";
import { toggle } from "../toggle";
import { ticketGuardsCard } from "../ticketguard";
import { exitCard } from "../exitcard";
import { kalshiEventCapCard } from "../kalshicap";
import { daytradeSwitch } from "../daytrade/switch";
import { getTickerVisible, onTickerVisible, setTickerVisible, syncTickerFromStatus } from "../newsstream";
import { accountsShownPanel } from "./acctshown";

function managerName(): HTMLElement {
  return h("input", { type: "text", name: "username", value: "jeszie", autocomplete: "username", hidden: true, tabindex: "-1", "aria-hidden": "true" });
}

export function firstRun(root: HTMLElement, s: any, done: () => void) {
  if (!s.may_send_secrets)
    return clear(
      root,
      panel("First-run setup", note(`A password is never taken over plain HTTP from another machine. Open ${s.https_address} (HTTPS), or this page on the server itself.`, "warn")),
    );
  const a = h("input", { type: "password", autocomplete: "new-password", "aria-label": "Password", required: true }) as HTMLInputElement;
  const b = h("input", { type: "password", autocomplete: "new-password", "aria-label": "Password again", required: true }) as HTMLInputElement;
  const msg = h("div", { "aria-live": "polite" });
  const form = h(
    "form",
    { class: "ticket signin" },
    managerName(),
    h("label", { class: "row" }, "Password ", a),
    h("label", { class: "row" }, "Again ", b),
    h("button", { type: "submit", class: "primary" }, "Set the password"),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const p = passwordProblem(a.value, b.value);
    if (p) return clear(msg, note(p, "bad"));
    const r = await post("/api/setup/password", { password: a.value });
    a.value = b.value = "";
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    history.replaceState(null, "", "/setup");
    done();
  });
  clear(
    root,
    panelHint("First-run setup", "Choose the password for this screen: 12 characters or more. Only a slow salted hash of it is kept.", form, msg),
  );
}

export function login(root: HTMLElement, s: any, done: () => void) {
  if (!s.may_send_secrets)
    return clear(root, panel("Log in", note(`Passwords go only over HTTPS. Open ${s.https_address}.`, "warn")));
  const user = h("input", { type: "text", name: "username", value: "jeszie", autocomplete: "username", autocapitalize: "none", spellcheck: "false", "aria-label": "Username" }) as HTMLInputElement;
  const pw = h("input", { type: "password", name: "password", autocomplete: "current-password", "aria-label": "Password", required: true }) as HTMLInputElement;
  const msg = h("div", { "aria-live": "polite" });
  const form = h(
    "form",
    { class: "ticket signin" },
    h("label", { class: "row" }, "Username ", user),
    h("label", { class: "row" }, "Password ", pw),
    h("button", { type: "submit", class: "primary" }, "Log in"),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const r = await post("/api/login", { username: user.value, password: pw.value });
    pw.value = "";
    const err = errorOf(r);
    if (err) return clear(msg, note(err, "bad"));
    done();
  });
  const logo = h("img", { class: "login-logo", src: "/jz-terminal-logo.svg", alt: "JZ Terminal", width: "360", height: "112" });
  clear(root, h("section", { class: "panel", "aria-label": "JZ Terminal" }, logo, form, signInButtons(s.https_address, done, msg), msg));
  pw.focus();
}

export function boxSlot(first: Login | undefined, pick: (s: any) => Login | undefined, o: { form?: HTMLElement | null; test?: HTMLElement | null; more?: HTMLElement | null; then?: (s: any) => void; disconnected?: (res: any) => void }) {
  const slot = h("div", {});
  const refresh = async (res?: any) => {
    if (res !== undefined) o.disconnected?.(res);
    const r = await get("/api/setup/status");
    if (errorOf(r)) return;
    window.dispatchEvent(new CustomEvent("station:telegram", { detail: r.data.telegram_usable }));
    window.dispatchEvent(new CustomEvent("station:setup-status", { detail: r.data }));
    o.then?.(r.data);
    draw(pick(r.data));
  };
  const draw = (l: Login | undefined) => clear(slot, loginBox(l, { ...o, done: refresh }));
  draw(first);
  return { el: slot, refresh };
}

export async function setup(root: HTMLElement) {
  clear(root, note("Reading…"));
  const r = await get("/api/setup/status");
  const err = errorOf(r);
  if (err) return clear(root, note(err, "bad"));
  const s = r.data;
  const sw = newsSwitches(s.news_providers ?? []);
  setupTabs(
    root,
    s,
    {
      signin: [passwordPanel(), keysPanel(), textSizePanel(), tonePanel(), hotkeysPanel()],
      brokers: [brokerPick(s, sw), accountsShownPanel(), ticketGuardsCard(), exitCard(), kalshiEventCapCard(), daytradeSwitch()],
      news: [newsTickerSwitch(s.news_ticker), newsPick(s, sw), notUsed()],
      alerts: [telegramPanel(s), claudePanel(), packPanel()],
    },
    sw,
  );
}

function brokerPick(s: any, sw: Switches): HTMLElement {
  const ibkr = (x: any): Mark =>
    x.ibkr_off
      ? { word: "off", kind: "off" }
      : typeof x.paper_account === "string" && x.paper_account
        ? { word: "connected", kind: "ok" }
        : { word: "error", kind: "bad", why: String(x.paper_account_problem ?? "") };
  return setupPick(
    "setup.pick.brokers",
    s,
    [
      { id: "ibkr", name: "IBKR", panes: [ibkrPane(s)], mark: ibkr },
      { id: "schwab", name: "SCHWAB", panes: [schwabPanel(), schwabTradingPanel()], mark: (x) => loginMark(x.logins?.schwab) },
      { id: "kalshi", name: "KALSHI", panes: [kalshiPanel(s)], mark: (x) => loginMark(x.logins?.[x.kalshi?.site === "live" ? "kalshi_live" : "kalshi_demo"]) },
      { id: "alpaca", name: "ALPACA", panes: [vendorCard(s, "alpaca", sw, "broker")], mark: (x) => loginMark(x.logins?.alpaca) },
      { id: "webull", name: "WEBULL", panes: [vendorCard(s, "webull", sw)], mark: (x) => loginMark(x.logins?.webull) },
      { id: "moomoo", name: "MOOMOO", panes: [moomooPanel(), moomooTradePanel()], mark: moomooMark },
    ],
  );
}

export function moomooMark(x: any): Mark {
  const m = x?.moomoo;
  if (!m) return { word: "data", kind: "off" };
  if (!m.key) return { word: "no key", kind: "off" };
  if (!m.tested) return { word: "not tested", kind: "warn" };
  return m.tested.ok ? { word: "connected", kind: "ok" } : { word: "test failed", kind: "bad", why: String(m.tested.words ?? "") };
}

function newsPick(s: any, sw: Switches): HTMLElement {
  const src = (code: string) => (_x: any): Mark => {
    const p = sw.list().find((q) => q.code === code);
    if (!p || !p.on) return { word: "off", kind: "off" };
    return failing(p) ? { word: "error", kind: "bad", why: String(p.detail || p.state || "") } : { word: "on", kind: "ok" };
  };
  return setupPick(
    "setup.pick.news",
    s,
    [
      {
        id: "ibkr",
        name: "IBKR NEWS",
        panes: [newsPanel(s.news_providers ?? [], sw)],
        mark: () => {
          const ps = sw.list().filter((p) => !isOutside(p));
          return ps.some((p) => failing(p)) ? { word: "error", kind: "bad" } : ps.some((p) => p.on) ? { word: "on", kind: "ok" } : { word: "off", kind: "off" };
        },
      },
      { id: "scanner", name: "SCANNER", panes: [scannerPanel()], mark: () => ({ word: "switch", kind: "off" }) },
      { id: "bigdata", name: "BIGDATA", panes: [vendorCard(s, "bigdata", sw)], mark: src("BIGDATA") },
      { id: "finnhub", name: "FINNHUB", panes: [vendorCard(s, "finnhub", sw)], mark: src("FINNHUB") },
      { id: "wirealpha", name: "WIREALPHA", panes: [vendorCard(s, "wirealpha", sw)], mark: src("WIREALPHA") },
      { id: "marketnews", name: "MARKETNEWS", panes: [vendorCard(s, "marketnews", sw)], mark: src("MARKETNEWS") },
      { id: "alpaca", name: "ALPACA", panes: [vendorCard(s, "alpaca", sw, "news")], mark: src("ALPACA") },
      { id: "sec", name: "SEC", panes: [secCard(s, sw)], mark: src("SEC") },
      { id: "moomoo-news", name: "MOOMOO", panes: [moomooNewsCard(sw)], mark: src("MOOMOO") },
      { id: "browserbase", name: "BROWSERBASE", panes: [vendorCard(s, "browserbase", sw)], mark: (x) => loginMark(x.logins?.browserbase) },
      { id: "scoreboard", name: "SCOREBOARD", panes: [scoreboardPanel()], mark: () => ({ word: "counts", kind: "off" }) },
    ],
    { on: (d) => sw.on(d) },
  );
}

export function telegramPanel(s: any): HTMLElement {
  const msg = h("div", { "aria-live": "polite" });
  const token = h("input", { type: "password", autocomplete: "off", spellcheck: "false", "aria-label": "Bot token" }) as HTMLInputElement;
  const chat = h("input", { type: "password", autocomplete: "off", inputmode: "numeric", "aria-label": "Chat id" }) as HTMLInputElement;
  const form = h(
    "form",
    { class: "ticket" },
    h("label", { class: "row" }, "Bot token ", token),
    h("label", { class: "row" }, "Chat id ", chat),
    h("button", { type: "submit", class: "primary", disabled: !s.may_send_secrets }, "Save to .env"),
  );
  const test = h("button", { type: "button" }, "Test message");
  const fields = h("div", { class: "fields" }, field("Bot token", s.telegram_bot_token), field("Chat id", s.telegram_chat_id));
  const box = boxSlot(s.logins?.telegram, (x) => x.logins?.telegram, {
    form,
    test,
    then: (x) => clear(fields, field("Bot token", x.telegram_bot_token), field("Chat id", x.telegram_chat_id)),
  });
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const res = await post("/api/setup/telegram", { token: token.value, chat_id: chat.value });
    token.value = chat.value = "";
    const e2 = errorOf(res);
    if (e2) return clear(msg, note(e2, "bad"));
    clear(msg, note("Saved. Test it.", "good"));
    box.refresh();
  });
  test.addEventListener("click", async () => {
    const res = await post("/api/setup/telegram/test", {});
    const e2 = errorOf(res);
    clear(msg, e2 ? note(e2, "bad") : note(res.data.detail, res.data.sent ? "good" : "bad"));
    if (!e2 && !res.data.wait) box.refresh();
  });
  return panelHint(
    "Telegram",
    "Saved to .env and never shown again. DISCONNECT removes them and stops phone alerts.",
    fields,
    s.may_send_secrets ? null : note("The token is taken only over HTTPS or on the server itself.", "warn"),
    box.el,
    msg,
  );
}

export function kalshiPanel(s: any): HTMLElement {
  const k = s.kalshi ?? {};
  const msg = h("div", { "aria-live": "polite" });
  const word = (site: string) => (site === "live" ? "Live" : "Demo");
  const said = (x: any) => {
    window.dispatchEvent(new CustomEvent("station:kalshi", { detail: x }));
    clear(
      info,
      field("Kalshi key", x.set ? "set" : `not set for ${word(x.site)}`),
      field("Site in use", x.site === "live" ? h("span", { class: "live-mark" }, "LIVE") : "Demo"),
      switchBtn(x),
    );
  };
  const switchBtn = (x: any) => {
    const other = x.site === "live" ? "demo" : "live";
    if (!x[`${other}_set`]) return null;
    const b = h("button", { type: "button", class: "mini" }, `Use ${word(other)}`);
    b.addEventListener("click", async () => {
      const r = await post("/api/setup/kalshi/site", { site: other });
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      clear(msg);
      said(r.data.kalshi);
      const again = await get("/api/setup/status");
      if (!errorOf(again) && sec.isConnected) sec.replaceWith(kalshiPanel({ ...again.data, may_send_secrets: s.may_send_secrets }));
    });
    return b;
  };
  const info = h("div", { class: "fields" });
  const siteBox = (which: "demo" | "live") => {
    const keyId = h("input", { type: "password", autocomplete: "off", spellcheck: "false", autocapitalize: "none", "data-1p-ignore": "true", "data-lpignore": "true", "aria-label": `${word(which)} key ID` }) as HTMLInputElement;
    const pem = h("textarea", { rows: 4, autocomplete: "off", spellcheck: "false", autocapitalize: "none", "data-1p-ignore": "true", "data-lpignore": "true", placeholder: "-----BEGIN PRIVATE KEY-----", "aria-label": `${word(which)} private key` }) as HTMLTextAreaElement;
    const file = h("input", { type: "file", accept: ".pem,.key,.txt,text/plain", "aria-label": `${word(which)} private key file` }) as HTMLInputElement;
    let picked = "";
    const pickedSaid = h("span", { class: "dim" });
    file.addEventListener("change", async () => {
      const f = file.files?.[0];
      file.value = "";
      if (!f) return;
      if (f.size > 16384) return clear(msg, note("That file is too big to be a private key.", "bad"));
      picked = await f.text();
      clear(pickedSaid, "file read");
    });
    const empty = () => {
      keyId.value = pem.value = file.value = "";
      picked = "";
      clear(pickedSaid);
    };
    window.addEventListener("pagehide", empty, { once: true });
    const form = h(
      "form",
      { class: "ticket", autocomplete: "off" },
      h("label", { class: "row" }, "Key ID ", keyId),
      h("label", { class: "row" }, "Private key ", pem),
      h("label", { class: "row" }, "or file ", file, " ", pickedSaid),
      h("button", { type: "submit", class: "primary", disabled: !s.may_send_secrets }, "Save key"),
    );
    const test = h("button", { type: "button" }, "Test");
    const box = boxSlot(s.logins?.[`kalshi_${which}`], (x) => x.logins?.[`kalshi_${which}`], {
      form,
      test: (k.site ?? "demo") === which ? test : h("span", { class: "dim small" }, `Test reads the site in use: Use ${word(which)} first`),
      then: (x) => said(x.kalshi ?? {}),
    });
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const body = { site: which, key_id: keyId.value, private_key: pem.value.trim() ? pem.value : picked };
      empty();
      const r = await post("/api/setup/kalshi", body);
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      said(r.data.kalshi);
      const inUse = r.data.kalshi?.site ?? "demo";
      clear(msg, note(which === inUse ? "Saved. Test it." : `Saved for ${word(which)}. The site in use is still ${word(inUse)}.`, "good"));
      box.refresh();
    });
    test.addEventListener("click", async () => {
      clear(msg, note("Asking Kalshi…"));
      const r = await post("/api/setup/kalshi/test", {});
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      if (r.data.kalshi) said(r.data.kalshi);
      clear(msg, note(r.data.detail, r.data.ok ? "good" : "bad"));
      if (!r.data.wait) box.refresh();
    });
    return h("div", { class: "k-site" }, h("h3", {}, which === "live" ? h("span", { class: "live-mark" }, "LIVE") : "Demo (practice, mock money)"), box.el);
  };
  said(k);
  const sec = panelHint(
    "Kalshi",
    "API key ID and .pem private key per site (Demo or Live), stored owner-only. DISCONNECT removes that site's keys (Live requires screen password).",
    s.may_send_secrets ? null : note("The key is taken only over HTTPS or on the server itself.", "warn"),
    info,
    siteBox("demo"),
    siteBox("live"),
    msg,
  );
  return sec;
}

function ibkrPane(s: any): HTMLElement {
  const slot = h("div", {}, paperAccountPanel(s));
  let off = s.ibkr_off === true;
  const seen = (e: Event) => {
    if (!slot.isConnected) return window.removeEventListener("station:setup-status", seen);
    const x = (e as CustomEvent).detail;
    if (!x || (x.ibkr_off === true) === off) return;
    off = x.ibkr_off === true;
    clear(slot, paperAccountPanel(x));
  };
  window.addEventListener("station:setup-status", seen);
  return slot;
}

export function paperAccountPanel(s: any): HTMLElement {
  if (s.ibkr_off) return panelHint("IBKR paper account", "Read from the Gateway; you never type it. While the IBKR_OFF file exists, nothing is read from the Gateway.", note("IBKR is off (IBKR_OFF). Nothing is read."));
  const msg = h("div", { "aria-live": "polite" });
  const account = typeof s.paper_account === "string" ? s.paper_account : "";
  let pin: HTMLElement | null = null;
  if (account.startsWith("DU") && s.may_send_secrets) {
    const b = h("button", { type: "button", class: "mini" }, "Pin") as HTMLButtonElement;
    b.addEventListener("click", async () => {
      b.disabled = true;
      const r = await post("/api/setup/paper-account/pin", { account });
      b.disabled = false;
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      const ok = h("button", { type: "button", class: "primary" }, "Confirm") as HTMLButtonElement;
      ok.addEventListener("click", async () => {
        ok.disabled = true;
        const r2 = await post("/api/setup/paper-account/pin", { account, confirm: true });
        const e2 = errorOf(r2);
        if (e2) return clear(msg, note(e2, "bad"));
        clear(msg, note("Pinned.", "good"));
        box.refresh();
      });
      clear(msg, note(String(r.data.confirm ?? ""), "warn"), ok);
    });
    pin = b;
  }
  const test = h("button", { type: "button" }, "Test");
  const box = boxSlot(s.logins?.paper_pin, (x) => x.logins?.paper_pin, { form: pin, test });
  test.addEventListener("click", () => {
    clear(msg);
    box.refresh();
  });
  return panelHint(
    "IBKR paper account",
    "Read from the Gateway; you never type it. Pin writes that account to .env as IBKR_PAPER_ACCOUNT, after one confirm; it is checked at the next 8:00 Gateway start (and from the service's next restart), and any other account is then refused. Pin refuses when the Gateway reports more than one account. The box is CONNECTED while the Gateway reports the pinned account, and locked; another account opens it. DISCONNECT (Unpin) takes the line out of .env after one confirm: the account is no longer checked. It is refused while a paper order was sent with no answer yet.",
    account ? h("p", {}, num(account, s.paper_account_src)) : note(`Not read: ${s.paper_account_problem}`, "bad"),
    box.el,
    msg,
  );
}

function passwordPanel(): HTMLElement {
  const cur = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Current password", required: true }) as HTMLInputElement;
  const a = h("input", { type: "password", autocomplete: "new-password", "aria-label": "New password", required: true }) as HTMLInputElement;
  const b = h("input", { type: "password", autocomplete: "new-password", "aria-label": "New password again", required: true }) as HTMLInputElement;
  const msg = h("div", { "aria-live": "polite" });
  const form = h(
    "form",
    { class: "ticket" },
    managerName(),
    h("label", { class: "row" }, "Current password ", cur),
    h("label", { class: "row" }, "New password ", a),
    h("label", { class: "row" }, "New password again ", b),
    h("button", { type: "submit" }, "Change the password"),
  );
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    const p = passwordProblem(a.value, b.value);
    if (p) return clear(msg, note(p, "bad"));
    const res = await post("/api/setup/password/change", { current: cur.value, new: a.value });
    cur.value = a.value = b.value = "";
    const e2 = errorOf(res);
    clear(msg, e2 ? note(e2, "bad") : note("Changed. Every other browser is logged out. Sign-in keys are kept.", "good"));
    if (e2) cur.focus();
  });
  return panelHint(
    "Screen password",
    "Reset on server: installed/station reset-screen-password. Changing logs out other browsers; keys stay (clear with forget-signin-keys).",
    form,
    msg,
  );
}

const LOCK = "five wrong tries in a row, here, at the login or with a key, lock it for a minute, and each wrong try after that doubles the lock, up to an hour";
export function passwordWords(e: string): string {
  if (!/^wrong password/.test(e)) return e;
  if (/no tries left/.test(e)) return "Wrong screen password: no tries left. It is locked for a minute, and each wrong try after that doubles the lock, up to an hour.";
  const n = /(\d+) tr(?:y|ies) left/.exec(e)?.[1];
  if (n) return `Wrong screen password: ${n} ${n === "1" ? "try" : "tries"} left; ${LOCK}.`;
  return `Wrong screen password: ${LOCK}.`;
}

const refused = (said: HTMLElement, box: HTMLInputElement, e: string) => {
  clear(said, note(passwordWords(e), "bad"));
  box.value = "";
  box.focus();
};

export function keysPanel(): HTMLElement {
  const body = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  const pwBox = (label: string) => h("input", { type: "password", autocomplete: "current-password", "aria-label": label, placeholder: "screen password" }) as HTMLInputElement;
  const load = async (line?: HTMLElement, opened?: number) => {
    const r = await get("/api/keys");
    const e = errorOf(r);
    if (e) return clear(body, note(e, "bad"));
    const d = r.data;
    void keysKept(true);
    const rows = (d.keys as any[]).map((k) => keyRow(k, pwBox, msg, () => void load(), k.id === opened));
    const name = h("input", { type: "text", maxlength: "40", "aria-label": "Key name", placeholder: "name, e.g. MacBook Touch ID" }) as HTMLInputElement;
    // Passkeys cannot be created inside the Mac app window without a paid Apple developer account.
    const app = inMacApp();
    const kind = h(
      "select",
      { "aria-label": "Key kind" },
      app ? h("option", { value: "mac_app" }, "The Mac app's Touch ID") : h("option", { value: "passkey" }, "This device or a security key"),
    ) as HTMLSelectElement;
    const kindLine = app
      ? `Add browser passkeys or YubiKeys from Safari/Chrome at ${d.here ?? "the HTTPS address"}.`
      : "Touch ID, YubiKey or phone passkey.";
    const pw = pwBox("Screen password to add a key");
    const add = h("button", { type: "button" }, "Add key") as HTMLButtonElement;
    const area = h("div", { class: "key-add" });
    const said = h("div", { "aria-live": "polite" });
    const stepOne = (line?: HTMLElement) => {
      add.disabled = false;
      clear(said, line ?? "");
      clear(
        area,
        said,
        h("div", { class: "row" }, name, " ", kind, " ", pw, " ", add),
        h("p", { class: "key-kind dim" }, kindLine),
      );
    };
    const stepTwo = (k: "passkey" | "mac_app", begin: any) => {
      const ms = Number(begin.timeout_ms) || 60_000;
      const until = Date.now() + ms;
      const left = h("span", { class: "key-left" });
      const tickDown = () => {
        const s = Math.ceil((until - Date.now()) / 1000);
        if (s <= 0) {
          clearInterval(timer);
          return stepOne(note("That took more than a minute. Press Add key again.", "bad"));
        }
        left.textContent = `${s} s left`;
      };
      const timer = setInterval(tickDown, 1000);
      const go = h(
        "button",
        { type: "button", class: "primary key-go" },
        k === "mac_app" ? "Step 2 of 2: click here, then touch the Touch ID sensor" : "Step 2 of 2: click here, then touch your key",
      ) as HTMLButtonElement;
      const cancel = h("button", { type: "button" }, "Cancel") as HTMLButtonElement;
      cancel.addEventListener("click", () => {
        clearInterval(timer);
        stepOne();
      });
      // The browser's prompt opens from this click: makeKey before any await.
      go.addEventListener("click", () => {
        clearInterval(timer);
        go.disabled = true;
        clear(area, note(k === "mac_app" ? "Waiting for Touch ID" : "Waiting for your key: look for the browser's own window", "info"));
        const made = makeKey(k, begin);
        void (async () => {
          try {
            const f = await post("/api/keys/add/finish", await made);
            const e2 = errorOf(f);
            if (e2) return stepOne(note(`${e2}. Press Add key again.`, "bad"));
            const press = k === "mac_app" ? "Touch ID" : "Fingerprint or key";
            void load(note(`Added: ${f.data.name}. Try it: log out and press ${press} on the login page.`, "good"), Number(f.data.id));
          } catch (x) {
            stepOne(note(whyNot(x, "Add key", true), "bad"));
          }
        })();
      });
      clear(area, h("div", { class: "row key-two" }, go, " ", left, " ", cancel));
      tickDown();
      go.focus();
      go.scrollIntoView?.({ block: "center" });
    };
    add.addEventListener("click", async () => {
      add.disabled = true;
      const k = kind.value as "passkey" | "mac_app";
      const b = await post("/api/keys/add/begin", { name: name.value, kind: k, password: pw.value });
      pw.value = "";
      add.disabled = false;
      const e1 = errorOf(b);
      if (e1) return refused(said, pw, e1);
      stepTwo(k, b.data);
    });
    const here = passkeysHere(d.here) || inMacApp();
    if (d.keys.length < d.max && here) stepOne(line);
    clear(
      body,
      rows.length ? h("table", { class: "keys" }, h("tbody", {}, ...rows)) : note("No key yet.", "info"),
      d.keys.length >= d.max
        ? h("div", {}, line ?? "", note(`${d.max} keys at most: remove one first.`, "info"))
        : here
          ? area
          : note(d.here ? `Keys are added at ${d.here}.` : "Keys need the terminal's HTTPS address set.", "info"),
    );
  };
  void load();
  return panelHint(
    "Sign-in keys",
    "Passkeys or security keys in place of the screen password. Adding, removing or changing a key requires the password. Clear all on server: installed/station forget-signin-keys.",
    body,
    msg,
  );
}

function keyRow(k: any, pwBox: (l: string) => HTMLInputElement, msg: HTMLElement, reload: () => void, open = false): HTMLElement {
  const act = h("td", {});
  const used = k.last_used ? `used ${nyTime(k.last_used)}` : "not used yet";
  const remove = h("button", { type: "button", class: "mini danger" }, "Remove");
  remove.addEventListener("click", () => {
    const pw = pwBox(`Screen password to remove ${k.name}`);
    const yes = h("button", { type: "button", class: "danger" }, "Remove") as HTMLButtonElement;
    const said = h("div", { "aria-live": "polite" });
    yes.addEventListener("click", async () => {
      const r = await post("/api/keys/remove", { id: k.id, password: pw.value });
      pw.value = "";
      const e = errorOf(r);
      if (e) return refused(said, pw, e);
      clear(msg, note(r.data.words, "good"));
      reload();
    });
    clear(act, said, pw, " ", yes);
  });
  const touch = k.kind === "mac_app" ? null : h("button", { type: "button", class: "mini" }, "Touch alone");
  const switches = () => {
    const si = h("input", { type: "checkbox", checked: !!k.touch_ok_signin }) as HTMLInputElement;
    const ap = h("input", { type: "checkbox", checked: !!k.touch_ok_approve }) as HTMLInputElement;
    const pw = pwBox(`Screen password to change ${k.name}`);
    const save = h("button", { type: "button" }, "Save") as HTMLButtonElement;
    const said = h("div", { "aria-live": "polite" });
    save.addEventListener("click", async () => {
      const r = await post("/api/keys/switch", { id: k.id, signin: si.checked, approve: ap.checked, password: pw.value });
      pw.value = "";
      const e = errorOf(r);
      if (e) return refused(said, pw, e);
      clear(msg, note("Saved.", "good"));
      reload();
    });
    clear(
      act,
      open && k.kind === "security_key" && !k.touch_ok_signin
        ? note("Touch alone is OFF.", "info")
        : "",
      h("div", { class: "key-switch" }, h("label", {}, si, " Touch alone to sign in"), h("span", { class: "dim" }, " (no PIN)")),
      h(
        "div",
        { class: "key-switch" },
        h("label", {}, ap, " Touch alone to approve"),
        h("span", { class: "dim" }, " (no PIN)"),
      ),
      said,
      h("div", {}, pw, " ", save),
    );
  };
  touch?.addEventListener("click", switches);
  const loose = [k.touch_ok_signin ? "sign in" : "", k.touch_ok_approve ? "approve" : ""].filter(Boolean);
  clear(act, touch ?? "", " ", remove);
  if (open && touch) switches();
  return h(
    "tr",
    {},
    h("td", {}, num(k.name, k.src)),
    h("td", { class: "dim" }, k.kind_words),
    h("td", { class: "dim small" }, `added ${nyTime(k.added)}; ${used}`),
    h("td", { class: loose.length ? "warn small" : "dim small" }, loose.length ? `touch alone: ${loose.join(", ")}` : k.signed ? "" : "not signed: not used"),
    act,
  );
}

export function packPanel(): HTMLElement {
  const host = h("div", {}, note("Reading…"));
  const load = async () => {
    const r = await get("/api/setup/pack");
    const err = errorOf(r);
    if (err) return clear(host, note(err, "bad"));
    const d = r.data;
    const rebuild = h("button", { type: "button" }, "Rebuild");
    rebuild.addEventListener("click", async () => {
      clear(host, note("Building…"));
      const res = await post("/api/setup/pack/rebuild", {});
      const e = errorOf(res);
      if (e) return clear(host, note(e, "bad"));
      load();
    });
    clear(
      host,
      d.built_at
        ? h("div", { class: "fields" }, field("Size", num(`${Number(d.tokens).toLocaleString("en-US")} tokens of ${Number(d.size).toLocaleString("en-US")}`, d.src)), field("Built", `${nyTime(d.built_at)} (${d.why})`), field("Holds", String(d.holds ?? "").split(",").join(", ")), field("Left out", d.left_out ? String(d.left_out).split(",").join(", ") : "nothing"))
        : h("p", { class: "dim" }, "Not built yet."),
      rebuild,
    );
  };
  load();
  return panelHint("ASKJ's data pack", "Cached context pack built by the program (books, orders, watchlists, drawings, recent headlines and bars).", host);
}

export function newsTickerSwitch(tickerInfo?: any): HTMLElement {
  if (tickerInfo && typeof tickerInfo.on === "boolean") {
    syncTickerFromStatus({ news_ticker: tickerInfo });
  }
  const msg = h("div", { "aria-live": "polite" });
  const stateHost = h("span", {});
  let curSrc: string | undefined = typeof tickerInfo?.src === "string" ? tickerInfo.src : undefined;
  let on = typeof tickerInfo?.on === "boolean" ? tickerInfo.on : getTickerVisible();

  const swWrap = toggle({
    name: "News ticker",
    on,
    onToggle: async () => {
      const next = !on;
      const r = await setTickerVisible(next, true);
      const e = r ? errorOf(r) : null;
      if (e) {
        void setTickerVisible(on, false);
        return clear(msg, note(e, "bad"));
      }
      clear(msg);
      if (typeof r?.data?.news_ticker?.on === "boolean") {
        on = r.data.news_ticker.on;
        curSrc = r.data.news_ticker.src;
      } else {
        on = next;
      }
      draw();
    },
  });
  const btn = swWrap.querySelector("button") as HTMLButtonElement;
  const wordEl = btn.querySelector(".word") as HTMLElement;

  const draw = () => {
    btn.className = `onoff ${on ? "on" : "off"}`;
    btn.setAttribute("aria-checked", on ? "true" : "false");
    wordEl.textContent = on ? "ON" : "OFF";
    clear(
      stateHost,
      num(on ? "shown on Trade, in the News drawer and the News window" : "hidden", curSrc),
    );
  };

  const offVis = onTickerVisible((next) => {
    if (!wrap.isConnected && document.body.childElementCount > 0 && !document.body.contains(wrap)) {
      offVis();
      return;
    }
    if (on !== next) {
      on = next;
      draw();
    }
  });

  const wrap = h(
    "div",
    { class: "ap-switch", style: "margin-bottom:8px" },
    h(
      "h3",
      {},
      "NEWS TICKER",
      hint(
        "The moving headlines over the chart on Trade, and at the head of the News drawer and the News window.",
        "the news ticker",
      ),
    ),
    h("div", { class: "row" }, h("span", { class: "label" }, "Ticker strip "), swWrap, " ", stateHost),
    msg,
  );
  draw();
  return wrap;
}

export function newsPanel(list: any[], sw: Switches = newsSwitches(list)): HTMLElement {
  const host = h("div", {});
  const msg = h("div", { "aria-live": "polite" });
  const draw = (all: any[]) => {
    const ps = all.filter((p) => !isOutside(p));
    if (!ps.length) return clear(host, note("The Gateway has not listed the account's news providers yet.", "info"));
    clear(
      host,
      h(
        "table",
        {},
        h("tbody", {}, ...ps.map((p) => {
          return h(
            "tr",
            {},
            h("td", {}, num(p.code, p.src)),
            h("td", {}, String(p.name ?? "")),
            h("td", { class: p.state === "ok" ? "" : "dim" }, p.on ? (p.state === "ok" ? `${p.items ?? 0}` : String(p.detail || p.state)) : "off"),
            h("td", {}, switchButton(p, sw, msg)),
            p.credits_today != null ? h("td", { class: "dim" }, num(`${p.credits_today} credits today · ${p.credits_month} this month${p.query_units_month ? ` · ${p.query_units_month} query units before credits` : ""}`, p.credits_src)) : null,
          );
        })),
      ),
    );
  };
  sw.on(draw);
  return panelHint(
    "News providers",
    "IBKR Gateway news providers. Outside sources are configured on their own cards.",
    host,
    msg,
  );
}

export function scoreboardPanel(): HTMLElement {
  const host = h("div", {}, note("Reading…"));
  (async () => {
    const r = await get("/api/news/scoreboard");
    const err = errorOf(r);
    if (err) return clear(host, note(err, "bad"));
    const d = r.data;
    const ss: any[] = d.sources ?? [];
    if (!ss.length) return clear(host, note("No headlines kept yet.", "info"));
    const cell = (w: any, k: string, src: string, capped?: boolean) =>
      h("td", { class: "num r" }, w?.[k] == null ? "–" : num(capped ? `at least ${w[k]}` : String(w[k]), src));
    const lead = (x: any) =>
      x.lead_minutes == null
        ? x.lead_capped
          ? "– (newest 50,000)"
          : "–"
        : `${x.lead_minutes > 0 ? "+" : ""}${x.lead_minutes} min (${x.lead_capped ? `at least ${x.lead_stories}` : x.lead_stories})`;
    const headers: [string, string][] = [
      ["Source", ""],
      ["Days", "r"],
      ["Headlines", "r"],
      ["Yours", "r"],
      ["First", "r"],
      ["Summaries", "r"],
      ["Stories", "r"],
      ["Opened", "r"],
      ["Calls", "r"],
      ["Errors", "r"],
      ["Vs Dow Jones", ""],
    ];
    clear(
      host,
      h("div", { class: "sb-lines" }, ...ss.map((x) => h("p", {}, num(String(x.line), x.src, "prose")))),
      h(
        "div",
        { class: "sb-scroll" },
        h(
          "table",
          { class: "sb-table" },
          h("thead", {}, h("tr", {}, ...headers.map(([t, cls]) => h("th", cls ? { class: cls } : {}, t)))),
          h(
            "tbody",
            {},
            ...ss.flatMap((x) =>
              (x.windows ?? []).map((w: any, i: number) =>
                h(
                  "tr",
                  i === 0 ? { class: "sb-first" } : {},
                  h("td", { class: "sb-src" }, i === 0 ? String(x.name ?? x.code) : ""),
                  h("td", { class: "num r" }, String(w.days)),
                  cell(w, "brought", x.src, Boolean(w?.brought_capped)),
                  cell(w, "mine", x.src, Boolean(w?.mine_capped)),
                  cell(w, "first", x.src, Boolean(w?.first_capped)),
                  cell(w, "summaries", x.src),
                  cell(w, "stories", x.src),
                  cell(w, "opens", x.src),
                  cell(w, "calls", x.src),
                  cell(w, "errors", x.src),
                  h("td", { class: "sb-lead" }, i === 0 ? lead(x) : ""),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  })();
  return panelHint(
    "News sources",
    "30-day headline counts per source. Vs Dow Jones shows average lead (+) or lag (−) in minutes.",
    host,
  );
}

function claudePanel(): HTMLElement {
  const host = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const sec = panelHint(
    "ASKJ",
    "QUICK for lookups; DEEP for analysis. Daily budget warns at 50/80/100%; daily limit stops ASKJ until the next NY day.",
    host,
    msg,
  );
  (async () => {
    const r = await get("/api/setup/claude");
    const err = errorOf(r);
    if (err) return clear(host, note(err, "bad"));
    const d = r.data;
    const pick = (name: string, options: string[], value: string, label: string) =>
      h("label", { class: "row" }, label, h("select", { name, "aria-label": label }, ...options.map((o) => h("option", { value: o, selected: o === value }, o))));
    const money$ = (name: string, value: number, label: string, max: number) =>
      h("input", { name, type: "number", min: "0.10", max: String(max), step: "0.01", inputmode: "decimal", value: Number(value).toFixed(2), "aria-label": label }) as HTMLInputElement;
    const form = h(
      "form",
      { class: "ticket" },
      pick("quick_model", d.models, d.settings.quick_model, "QUICK model "),
      pick("quick_effort", d.efforts, d.settings.quick_effort, "QUICK effort "),
      pick("deep_model", d.models, d.settings.deep_model, "DEEP model "),
      pick("deep_effort", d.efforts, d.settings.deep_effort, "DEEP effort "),
      d.settings.live_model ? pick("live_model", d.models, d.settings.live_model, "LIVE Feed model ") : null,
      typeof d.settings.auto_fallback === "boolean"
        ? h("label", { class: "row" }, h("input", { type: "checkbox", name: "auto_fallback", checked: d.settings.auto_fallback !== false }), " Auto-failover across configured providers")
        : null,
      h("label", { class: "row" }, "Daily budget $ ", money$("daily_budget", d.settings.daily_budget, "Daily budget in dollars", d.cap_max)),
      h("label", { class: "row" }, "Daily limit $ ", money$("daily_limit", d.settings.daily_limit, "Daily limit in dollars", d.cap_max)),
      h("label", { class: "row" }, "Monthly credit $ ", money$("monthly_credit", d.settings.monthly_credit, "Monthly credit in dollars", 10000)),
      h("label", { class: "row" }, "Standard research runs a day (0: no limit) ", h("input", { name: "research_limit", type: "number", min: "0", max: "1000", step: "1", value: String(d.settings.research_limit ?? 0), "aria-label": "Standard research runs a day, 0 for no limit" })),
      typeof d.settings.lean_mode === "boolean"
        ? h("label", { class: "row" }, h("input", { type: "checkbox", name: "lean_mode", checked: d.settings.lean_mode === true }), " Lean / Tool-only mode (skip daily data pack, 8-turn window, capped output, no warmups)")
        : null,
      h("label", { class: "row" }, "Data pack size (tokens) ", h("input", { name: "pack_tokens", type: "number", min: "2000", max: "200000", step: "1000", value: String(d.settings.pack_tokens ?? 60000), "aria-label": "Data pack size in tokens" })),
      h(
        "label",
        { class: "row" },
        "Keep context ready (minutes, 0: off) ",
        h("input", { name: "keep_warm_minutes", type: "number", min: "0", max: String(d.keep_max ?? 240), step: "1", value: String(d.settings.keep_warm_minutes ?? 30), "aria-label": "Keep context ready, minutes, 0 for off" }),
        hint(`${d.keep_cost ?? ""} Keeps context cached after an answer (max ${d.keep_max ?? 240} min). QUICK and DEEP keep separate caches.`, "keeping the context ready"),
      ),
      h("label", { class: "row" }, h("input", { type: "checkbox", name: "web_on", checked: d.settings.web_on !== false }), ` Web search and fetch (up to ${d.web_uses ?? 5} each a reply; searches $10 per 1,000)`),
      h("label", { class: "row" }, "Sites ", h("select", { name: "web_mode", "aria-label": "Sites: any, only or never" }, ...[["any", "any site"], ["allowed", "only these"], ["blocked", "never these"]].map(([v, l]) => h("option", { value: v, selected: (d.settings.web_allowed?.length ? "allowed" : d.settings.web_blocked?.length ? "blocked" : "any") === v }, l))), " ", h("input", { name: "web_sites", value: (d.settings.web_allowed?.length ? d.settings.web_allowed : d.settings.web_blocked ?? []).join(", "), placeholder: "reuters.com, ft.com", "aria-label": "Sites" })),
      h("p", { class: "dim small" }, num(`today ${money(d.spent_today)} of ${money(d.settings.daily_budget)} budget · month ${money(d.month_spent)} of ${money(d.settings.monthly_credit)}`, d.src.daily_budget)),
      h("button", { type: "submit", class: "primary" }, "Save"),
    ) as HTMLFormElement;
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const f = new FormData(form);
      const body: Record<string, unknown> = {
        quick_model: String(f.get("quick_model")),
        quick_effort: String(f.get("quick_effort")),
        deep_model: String(f.get("deep_model")),
        deep_effort: String(f.get("deep_effort")),
        daily_budget: Number(f.get("daily_budget")),
        daily_limit: Number(f.get("daily_limit")),
        monthly_credit: Number(f.get("monthly_credit")),
        pack_tokens: Number(f.get("pack_tokens")),
        research_limit: Number(f.get("research_limit")),
        keep_warm_minutes: Number(f.get("keep_warm_minutes")),
        web_on: f.get("web_on") === "on",
        web_allowed: f.get("web_mode") === "allowed" ? String(f.get("web_sites") ?? "") : "",
        web_blocked: f.get("web_mode") === "blocked" ? String(f.get("web_sites") ?? "") : "",
      };
      if (f.get("live_model")) body.live_model = String(f.get("live_model"));
      if (typeof d.settings.auto_fallback === "boolean") body.auto_fallback = f.get("auto_fallback") === "on";
      if (typeof d.settings.lean_mode === "boolean") body.lean_mode = f.get("lean_mode") === "on";
      const res = await post("/api/setup/claude", body);
      const e2 = errorOf(res);
      clear(msg, e2 ? note(e2, "bad") : note(res.data.changed ? "Saved." : "Nothing changed.", "good"));
    });
    const studioRow = h(
      "div",
      { class: "askj-setup-links" },
      h("a", { href: "/askj?tab=providers", "data-nav": "1", class: "button mini" }, "Open AskJ Studio & Providers ↗"),
    );
    clear(host, form, studioRow);
    // Optional compact provider key status (gracefully skipped when unmocked)
    if (d.settings.live_model) {
      const pr = await get("/api/askj/providers");
      if (pr.status === 200 && Array.isArray(pr.data?.providers)) {
        const pills = h(
          "div",
          { class: "askj-hero-pills", style: "margin-top:6px" },
          ...pr.data.providers.map((p: any) =>
            h("span", { class: `askj-prov-pill ${p.configured ? "on" : "off"}` }, h("span", { class: "askj-dot" }), `${p.id.toUpperCase()} ${p.configured ? "✓" : "—"}`),
          ),
        );
        host.append(pills);
      }
    }
  })();
  return sec;
}
