import { get, post, errorOf } from "../api";
import { h, num, panelHint, note, field, clear, hint } from "../ui";
import { loginBox } from "../logins";
import { tapButtons, type Proof } from "../keys";

export function schwabPanel(): HTMLElement {
  const body = h("div", {}, note("Reading…"));
  const msg = h("div", { "aria-live": "polite" });
  const results = h("div", { "aria-live": "polite" });
  const secretInput = (label: string) =>
    h("input", { type: "password", autocomplete: "off", spellcheck: "false", autocapitalize: "none", "data-1p-ignore": "true", "data-lpignore": "true", "aria-label": label }) as HTMLInputElement;
  const id = secretInput("Client ID");
  const secret = secretInput("Client Secret");
  const empty = () => {
    id.value = secret.value = "";
  };
  window.addEventListener("pagehide", empty, { once: true });

  const draw = (s: any) => {
    const saved = s.client === "saved";
    const form = h(
      "form",
      { class: "ticket", autocomplete: "off" },
      h("label", { class: "row" }, "Client ID ", id),
      h("label", { class: "row" }, "Client Secret ", secret),
      h("button", { type: "submit", class: "primary", disabled: !s.may_send_secrets }, "Save"),
    );
    const saveKey = async (b: { client_id: string; client_secret: string; confirm?: boolean }) => {
      const r = await post("/api/setup/schwab/key", b);
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      if (r.data.ends_sign_in) {
        const go = h("button", { type: "button", class: "mini" }, "Replace key");
        const drop = () => {
          b.client_id = b.client_secret = "";
        };
        window.addEventListener("pagehide", drop, { once: true });
        go.addEventListener("click", () => {
          const again = { ...b, confirm: true };
          drop();
          saveKey(again);
        });
        return clear(msg, h("div", {}, note(r.data.ends_sign_in, "bad"), go));
      }
      draw({ ...r.data.schwab, may_send_secrets: s.may_send_secrets });
      clear(msg, note(r.data.same ? "Already saved; the sign-in stands." : "Saved. Sign in.", "good"));
    };
    form.addEventListener("submit", async (e) => {
      e.preventDefault();
      const b = { client_id: id.value, client_secret: secret.value };
      empty();
      saveKey(b);
    });

    const cb = h("input", { type: "url", value: s.callback ?? "", spellcheck: "false", autocapitalize: "none", "aria-label": "Callback address" }) as HTMLInputElement;
    const saveCb = async (v: string) => {
      const r = await post("/api/setup/schwab/callback", { callback: v });
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      draw({ ...r.data.schwab, may_send_secrets: s.may_send_secrets });
      clear(msg, note("Callback saved.", "good"));
    };
    const cbForm = h("form", { class: "ticket" }, h("label", { class: "row" }, "Callback ", cb), h("button", { type: "submit" }, "Save"));
    cbForm.addEventListener("submit", (e) => {
      e.preventDefault();
      saveCb(cb.value);
    });
    const picks = (s.callbacks ?? []).map((v: string) => {
      const b = h("button", { type: "button", class: "mini", "aria-pressed": v === s.callback ? "true" : "false" }, v);
      b.addEventListener("click", () => saveCb(v));
      return b;
    });

    const signIn = saved
      ? h(
          "p",
          {},
          h("a", { class: "button primary", href: "/schwab/signin", target: "_blank", rel: "noopener" }, "Sign in to Schwab"),
          hint(
            "In the JZ Terminal Mac app, pick the https://127.0.0.1 callback, sign in, then copy the final URL and paste it below in the app.",
            "signing in from the Mac app",
          ),
        )
      : null;

    const pasted = h("input", { type: "password", autocomplete: "off", spellcheck: "false", autocapitalize: "none", "data-1p-ignore": "true", "aria-label": "Paste that whole address here" }) as HTMLInputElement;
    const pasteForm = h(
      "form",
      { class: "ticket", autocomplete: "off" },
      h("label", { class: "row" }, "Paste that whole address here ", pasted),
      h("button", { type: "submit" }, "Finish"),
      h("span", { class: "dim small" }, " within about 30 seconds"),
    );
    pasteForm.addEventListener("submit", async (e) => {
      e.preventDefault();
      const address = pasted.value;
      pasted.value = "";
      const r = await post("/api/setup/schwab/return", { address });
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      draw({ ...r.data.schwab, may_send_secrets: s.may_send_secrets });
      clear(msg);
    });

    const test = h("button", { type: "button" }, "Test");
    test.addEventListener("click", async () => {
      clear(results, note("Asking Schwab…"));
      const r = await post("/api/setup/schwab/test", {});
      const err = errorOf(r);
      if (err) return clear(results, note(err, "bad"));
      clear(
        results,
        ...(r.data.lines ?? []).map((l: any) => note(String(l.text), l.ok ? "good" : "bad")),
        r.data.shapes_file ? h("p", { class: "dim small" }, `field names written to ${r.data.shapes_file}`) : null,
      );
      if (r.data.schwab) draw({ ...r.data.schwab, may_send_secrets: s.may_send_secrets });
    });
    const out = h("button", { type: "button", class: "mini" }, "Sign out");
    const askOut = (words: string) => {
      const pw = h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password" }) as HTMLInputElement;
      const yes = h("button", { type: "button", class: "danger" }, "Sign out") as HTMLButtonElement;
      const keep = h("button", { type: "button" }, "Keep");
      keep.addEventListener("click", () => clear(msg));
      const send = async (p: Proof) => {
        yes.disabled = true;
        pw.value = "";
        const x = await post("/api/setup/schwab/signout", p);
        p.password = "";
        yes.disabled = false;
        const e2 = errorOf(x);
        if (e2) {
          ask(note(e2, "bad"));
          return pw.focus();
        }
        clear(msg, results);
        draw({ ...x.data.schwab, may_send_secrets: s.may_send_secrets });
      };
      const taps = tapButtons("schwab_signout", send, msg);
      const ask = (...first: (HTMLElement | null)[]) =>
        clear(msg, ...first, h("label", { class: "row" }, "Screen password ", pw), h("div", { class: "row" }, yes, taps, keep));
      yes.addEventListener("click", () => send({ password: pw.value }));
      ask(note(words, "warn"));
    };
    out.addEventListener("click", async () => {
      const r = await post("/api/setup/schwab/signout", {});
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      if (r.data.password) return askOut(String(r.data.confirm ?? ""));
      clear(results);
      draw({ ...r.data.schwab, may_send_secrets: s.may_send_secrets });
    });

    const askj = h("button", { type: "button", class: "mini", "aria-pressed": s.askj_on === false ? "false" : "true" }, s.askj_on === false ? "ASKJ: off" : "ASKJ: on");
    askj.addEventListener("click", async () => {
      const r = await post("/api/setup/schwab/askj", { on: s.askj_on === false });
      const err = errorOf(r);
      if (err) return clear(msg, note(err, "bad"));
      draw({ ...r.data.schwab, may_send_secrets: s.may_send_secrets });
    });

    const connected = s.login?.state === "connected";
    const box = loginBox(s.login, {
      form,
      test: saved ? test : null,
      done: () => {
        clear(results, msg);
        load();
      },
    });
    const last = s.last ? note(String(s.last.text), s.last.ok ? "good" : "bad") : null;
    const hl = s.helper;
    const helper = hl
      ? h("p", { class: `note ${hl.fault ? "bad" : hl.running ? "good" : "warn"}` }, num(String(hl.words) + (hl.last_error ? ` · last error: ${hl.last_error}` : ""), hl.src))
      : null;
    clear(
      body,
      s.may_send_secrets ? null : note("The Client Secret is taken only over HTTPS or on the server itself.", "warn"),
      h("div", { class: "fields" }, field("Schwab", num(String(s.words), s.src)), field("Client ID and Secret", saved ? "saved" : "not saved")),
      s.renew_failed ? note(`The last renewal failed: ${s.renew_failed}. Test tries once more.`, "bad") : null,
      s.ended_why ? note(String(s.ended_why), "bad") : null,
      helper,
      hl?.up_while_signed_out ? note(String(hl.up_while_signed_out), "bad") : null,
      hl ? h("div", {}, askj) : null,
      last,
      box,
      results,
      cbForm,
      h("p", { class: "dim small" }, "Must match the Schwab app. ", ...picks),
      signIn,
      saved ? pasteForm : null,
      s.state === "signed_in" && !connected ? h("div", {}, out) : null,
    );
  };

  const load = async () => {
    const r = await get("/api/setup/schwab");
    const err = errorOf(r);
    if (err) return clear(body, note(err, "bad"));
    draw(r.data);
  };
  load();
  window.addEventListener("focus", () => {
    if (body.isConnected) load();
  });

  return panelHint(
    "Schwab",
    "Market data and Schwab account. Sign-in lasts 7 days (5 days for ASKJ helper). Orders require SCHWAB TRADING on and your Confirm. CONNECTED locks Client ID and Secret; DISCONNECT signs out and forgets them.",
    body,
    msg,
  );
}
