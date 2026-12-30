import { post, errorOf } from "./api";
import { clock } from "./fmt";
import { h, clear, note, num } from "./ui";
import { tapButtons, type Proof } from "./keys";

export type Login = {
  name: string;
  title?: string;
  state: "not_set" | "saved" | "connected";
  why?: string | null;
  since?: string | null;
  checked?: string | null;
  blip?: { at?: string; why?: string } | null;
  src?: string;
};

const WORD: Record<string, string> = { not_set: "NOT SET", saved: "SAVED · NOT CONFIRMED", connected: "CONNECTED" };

export function stateWord(l: Login | undefined): HTMLElement {
  const s = l?.state ?? "not_set";
  return h("span", { class: `login-state ${s.replace("_", "-")}` }, num(WORD[s] ?? s, l?.src));
}

export function loginBox(l: Login | undefined, o: { form?: HTMLElement | null; test?: HTMLElement | null; more?: HTMLElement | null; done: (res?: any) => void }): HTMLElement {
  const box = h("div", { class: `login-box ${(l?.state ?? "not_set").replace("_", "-")}` });
  const msg = h("div", { "aria-live": "polite" });
  const state = l?.state ?? "not_set";
  const off = h("button", { type: "button", class: "danger" }, "DISCONNECT");
  off.addEventListener("click", () => ask(l!.name, msg, o.done));
  if (state === "connected") {
    clear(
      box,
      h("p", { class: "login-line" }, stateWord(l), ` · since ${clock(l?.since)} · last checked ${clock(l?.checked)}`),
      l?.blip?.why ? h("p", { class: "dim small" }, `last check could not reach it at ${clock(l.blip.at)} (${l.blip.why}); still connected`) : null,
      o.more ?? null,
      h("div", { class: "row login-acts" }, o.test ?? null, off),
      msg,
    );
    return box;
  }
  clear(
    box,
    h("p", { class: "login-line" }, stateWord(l)),
    state === "saved" ? h("p", { class: "small warn" }, String(l?.why || "Test has not been run since it was saved")) : null,
    o.more ?? null,
    o.form ?? null,
    h("div", { class: "row login-acts" }, o.test ?? null, state === "saved" ? off : null),
    msg,
  );
  return box;
}

async function ask(name: string, msg: HTMLElement, done: (res?: any) => void) {
  const r = await post("/api/setup/disconnect", { login: name });
  const err = errorOf(r);
  if (err) return clear(msg, note(err, "bad"));
  const pw = r.data.password
    ? (h("input", { type: "password", autocomplete: "current-password", "aria-label": "Screen password" }) as HTMLInputElement)
    : null;
  const yes = h("button", { type: "button", class: "danger" }, "Disconnect") as HTMLButtonElement;
  const keep = h("button", { type: "button" }, "Keep");
  keep.addEventListener("click", () => clear(msg));
  const send = async (p: Proof): Promise<void> => {
    yes.disabled = true;
    const body: any = { login: name, confirm: true, ...p };
    if (pw) pw.value = "";
    const x = await post("/api/setup/disconnect", body);
    body.password = "";
    yes.disabled = false;
    const e2 = errorOf(x);
    if (e2) {
      clear(msg, note(e2, "bad"), pw ? h("label", { class: "row" }, "Screen password ", pw) : null, h("div", { class: "row" }, yes, taps, keep));
      return pw?.focus();
    }
    done(x.data);
  };
  const taps: HTMLElement | null = pw ? tapButtons(`disconnect:${name}`, send, msg) : null;
  yes.addEventListener("click", () => send(pw ? { password: pw.value } : {}));
  clear(msg, note(String(r.data.confirm ?? ""), "warn"), pw ? h("label", { class: "row" }, "Screen password ", pw) : null, h("div", { class: "row" }, yes, taps, keep));
}
