import { afterEach, describe, expect, it, vi } from "vitest";
import { schwabPanel } from "../src/pages/schwab";

function answer(by: Record<string, unknown>) {
  const calls: { method: string; path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
    calls.push({ method: init.method ?? "GET", path, body: init.body ? JSON.parse(String(init.body)) : null });
    const key = Object.keys(by).sort((a, b) => b.length - a.length).find((k) => path.startsWith(k));
    const v = key ? by[key] : { error: "no such endpoint" };
    return new Response(JSON.stringify(v), { status: key ? 200 : 404 });
  });
  return calls;
}

const settle = async () => {
  for (let i = 0; i < 4; i++) await new Promise((r) => setTimeout(r, 0));
};

afterEach(() => vi.unstubAllGlobals());

const CALLBACKS = ["https://terminal.example.ts.net/schwab/callback", "https://127.0.0.1"];
const NOT_SET = { state: "not_set", words: "not set up", client: "not saved", callback: CALLBACKS[0], callbacks: CALLBACKS, last: null, may_send_secrets: true, src: "schwab/" };
const SIGNED_IN = { ...NOT_SET, state: "signed_in", words: "signed in until Mon Dec 7, 10:00 am", client: "saved" };

const input = (root: HTMLElement, label: string) => root.querySelector(`input[aria-label="${label}"]`) as HTMLInputElement;
const button = (root: HTMLElement, text: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === text) as HTMLButtonElement;

describe("Schwab on Setup", () => {
  it("takes the Client ID and Client Secret once, empties the boxes and never shows them", async () => {
    const calls = answer({ "/api/setup/schwab/key": { saved: true, schwab: { ...NOT_SET, state: "key_saved", words: "key saved, not signed in", client: "saved" } }, "/api/setup/schwab": NOT_SET });
    const root = schwabPanel();
    await settle();
    expect(root.textContent).toContain("not set up");
    expect(root.querySelector('a[href="/schwab/signin"]')).toBeNull();
    input(root, "Client ID").value = "ID-VALUE-1";
    input(root, "Client Secret").value = "SECRET-VALUE-1";
    (input(root, "Client ID").closest("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    const sent = calls.filter((c) => c.path === "/api/setup/schwab/key");
    expect(sent).toEqual([{ method: "POST", path: "/api/setup/schwab/key", body: { client_id: "ID-VALUE-1", client_secret: "SECRET-VALUE-1" } }]);
    expect(input(root, "Client ID").value).toBe("");
    expect(input(root, "Client Secret").value).toBe("");
    expect(root.innerHTML).not.toContain("SECRET-VALUE-1");
    expect(root.innerHTML).not.toContain("ID-VALUE-1");
    expect(root.textContent).toContain("key saved, not signed in");
    const a = root.querySelector('a[href="/schwab/signin"]') as HTMLAnchorElement;
    expect(a.target).toBe("_blank");
    const tip = a.parentElement?.querySelector(".hint-tip")?.textContent ?? "";
    expect(tip).toContain("In the JZ Terminal Mac app");
    expect(tip).toContain("pick the https://127.0.0.1 callback");
    expect(tip).toContain("paste it below in the app");
    expect(a.parentElement?.textContent).not.toContain("does nothing");
  });

  it("says before a different key ends the sign-in, and the same key keeps it", async () => {
    const ENDS = "This is a different Client ID or Client Secret: saving it ends the Schwab sign-in, and you sign in again after.";
    const keys: any[] = [];
    const replies = [
      { saved: false, ends_sign_in: ENDS, schwab: SIGNED_IN },
      { saved: true, schwab: { ...SIGNED_IN, state: "key_saved", words: "key saved, not signed in" } },
      { saved: true, same: true, schwab: SIGNED_IN },
    ];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      if (path === "/api/setup/schwab/key") {
        keys.push(JSON.parse(String(init.body)));
        return new Response(JSON.stringify(replies[keys.length - 1]), { status: 200 });
      }
      return new Response(JSON.stringify(SIGNED_IN), { status: 200 });
    });
    const root = schwabPanel();
    await settle();
    const submit = (idv: string, sv: string) => {
      input(root, "Client ID").value = idv;
      input(root, "Client Secret").value = sv;
      (input(root, "Client ID").closest("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    };
    submit("ID-VALUE-2", "SECRET-VALUE-2");
    await settle();
    expect(keys).toEqual([{ client_id: "ID-VALUE-2", client_secret: "SECRET-VALUE-2" }]);
    expect(root.textContent).toContain(ENDS);
    expect(root.textContent).toContain("signed in until");
    expect(root.innerHTML).not.toContain("SECRET-VALUE-2");
    button(root, "Replace key").click();
    await settle();
    expect(keys[1]).toEqual({ client_id: "ID-VALUE-2", client_secret: "SECRET-VALUE-2", confirm: true });
    expect(root.textContent).toContain("key saved, not signed in");
    submit("ID-VALUE-2", "SECRET-VALUE-2");
    await settle();
    expect(keys[2]).toEqual({ client_id: "ID-VALUE-2", client_secret: "SECRET-VALUE-2" });
    expect(root.textContent).toContain("Already saved; the sign-in stands.");
  });

  it("starts with the terminal's own callback and offers both addresses", async () => {
    const calls = answer({ "/api/setup/schwab/callback": { saved: true, schwab: { ...SIGNED_IN, callback: CALLBACKS[1] } }, "/api/setup/schwab": SIGNED_IN });
    const root = schwabPanel();
    await settle();
    expect(input(root, "Callback address").value).toBe(CALLBACKS[0]);
    button(root, CALLBACKS[1]).click();
    await settle();
    expect(calls.find((c) => c.path === "/api/setup/schwab/callback")?.body).toEqual({ callback: CALLBACKS[1] });
    expect(input(root, "Callback address").value).toBe(CALLBACKS[1]);
  });

  it("sends a pasted address once and empties the box; Test shows each read", async () => {
    const calls = answer({
      "/api/setup/schwab/return": { ok: true, text: "Signed in to Schwab until Mon Dec 7, 10:00 am.", schwab: { ...SIGNED_IN, last: { ok: true, text: "Signed in to Schwab until Mon Dec 7, 10:00 am." } } },
      "/api/setup/schwab/test": { ok: false, lines: [{ ok: true, text: "Linked accounts: 1 (…222)" }, { ok: false, text: "Quote: Schwab answered 401: Unauthorized" }], shapes_file: "logs/schwab/shapes-2026-11-30.json", schwab: SIGNED_IN },
      "/api/setup/schwab": { ...NOT_SET, state: "key_saved", words: "key saved, not signed in", client: "saved" },
    });
    const root = schwabPanel();
    await settle();
    const p = input(root, "Paste that whole address here");
    p.value = "https://127.0.0.1/?code=C0.x%40&state=s";
    (p.closest("form") as HTMLFormElement).dispatchEvent(new Event("submit"));
    await settle();
    expect(calls.filter((c) => c.path === "/api/setup/schwab/return").map((c) => c.body)).toEqual([{ address: "https://127.0.0.1/?code=C0.x%40&state=s" }]);
    expect(input(root, "Paste that whole address here").value).toBe("");
    expect(input(root, "Paste that whole address here").closest("form")?.textContent).toContain("within about 30 seconds");
    expect(root.textContent).toContain("Signed in to Schwab until");
    button(root, "Test").click();
    await settle();
    expect(root.textContent).toContain("Linked accounts: 1 (…222)");
    expect(root.textContent).toContain("Quote: Schwab answered 401: Unauthorized");
    expect(root.textContent).toContain("logs/schwab/shapes-2026-11-30.json");
    expect(button(root, "Sign out")).toBeTruthy();
  });

  it("asks for the screen password before Sign out while SCHWAB TRADING is on, and empties its box", async () => {
    const outs: any[] = [];
    const replies = [
      { password: true, confirm: "SCHWAB TRADING is on: it is turned off first, then the sign-in is forgotten. Type the screen password." },
      { error: "wrong password" },
      { saved: true, schwab: { ...NOT_SET, state: "key_saved", words: "key saved, not signed in", client: "saved" } },
    ];
    vi.stubGlobal("fetch", async (path: string, init: RequestInit) => {
      if (path === "/api/setup/schwab/signout") {
        outs.push(JSON.parse(String(init.body)));
        const r = replies[outs.length - 1];
        return new Response(JSON.stringify(r), { status: "error" in r ? 401 : 200 });
      }
      return new Response(JSON.stringify(SIGNED_IN), { status: 200 });
    });
    const root = schwabPanel();
    await settle();
    button(root, "Sign out").click();
    await settle();
    expect(outs).toEqual([{}]);
    expect(root.textContent).toContain("SCHWAB TRADING is on: it is turned off first");
    const signOut = () => [...root.querySelectorAll("button.danger")].find((b) => b.textContent === "Sign out") as HTMLButtonElement;
    input(root, "Screen password").value = "PW-VALUE-1";
    signOut().click();
    await settle();
    expect(outs[1]).toEqual({ password: "PW-VALUE-1" });
    expect(input(root, "Screen password").value).toBe("");
    expect(root.textContent).toContain("wrong password");
    input(root, "Screen password").value = "PW-VALUE-2";
    signOut().click();
    await settle();
    expect(outs[2]).toEqual({ password: "PW-VALUE-2" });
    expect(root.textContent).toContain("key saved, not signed in");
    expect(root.innerHTML).not.toContain("PW-VALUE");
  });

  it("says in one line whether the helper runs, its pin, its tools and its last error", async () => {
    const src = "the helper at 127.0.0.1:8781";
    const running = { running: true, fault: null, words: "Helper: running · schwab-mcp 0.1.0 · built for 95ab0d4 · 24 tools offered, 12 allowed", last_error: null, src };
    answer({ "/api/setup/schwab": { ...SIGNED_IN, helper: running } });
    let root = schwabPanel();
    await settle();
    const line = [...root.querySelectorAll("p.note")].find((p) => p.textContent?.startsWith("Helper:")) as HTMLElement;
    expect(line.textContent).toBe("Helper: running · schwab-mcp 0.1.0 · built for 95ab0d4 · 24 tools offered, 12 allowed");
    expect(line.className).toContain("good");
    expect(line.querySelector("[data-src]")?.getAttribute("data-src")).toBe(src);
    vi.unstubAllGlobals();
    const dark = { running: true, fault: "the helper offers write tools", words: "Helper: OFF for ASKJ: the helper offers write tools", last_error: "nothing answers at the helper's address", src };
    answer({ "/api/setup/schwab": { ...SIGNED_IN, helper: dark } });
    root = schwabPanel();
    await settle();
    const bad = [...root.querySelectorAll("p.note")].find((p) => p.textContent?.startsWith("Helper:")) as HTMLElement;
    expect(bad.className).toContain("bad");
    expect(bad.textContent).toContain("OFF for ASKJ");
    expect(bad.textContent).toContain("last error: nothing answers at the helper's address");
  });

  it("switches ASKJ's Schwab tools off and on", async () => {
    const helper = { running: true, fault: null, words: "Helper: running", last_error: null, src: "x" };
    const calls = answer({
      "/api/setup/schwab/askj": { saved: true, schwab: { ...SIGNED_IN, helper, askj_on: false } },
      "/api/setup/schwab": { ...SIGNED_IN, helper, askj_on: true },
    });
    const root = schwabPanel();
    await settle();
    button(root, "ASKJ: on").click();
    await settle();
    expect(calls.find((c) => c.path === "/api/setup/schwab/askj")?.body).toEqual({ on: false });
    expect(button(root, "ASKJ: off").getAttribute("aria-pressed")).toBe("false");
  });
});
