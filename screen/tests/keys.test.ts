import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  delete (window as any).ipc;
  delete (window as any).PublicKeyCredential;
});

const tick = () => new Promise((r) => setTimeout(r, 0));

function server(keys: any[], here = location.origin) {
  const sent: { path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const body = init.body ? JSON.parse(String(init.body)) : null;
    sent.push({ path, body });
    const answer = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
    if (path === "/api/keys") return answer({ keys, max: 10, here });
    if (path === "/api/keys/tap")
      return answer({ challenge: "Y2hhbGxlbmdl", rp_id: "terminal.example.ts.net", origin: here, allow: ["a2V5"], user_verification: "required", handle: "aGFuZGxl", action: body.action, timeout_ms: 60000 });
    if (path === "/api/login/key/begin")
      return answer({ challenge: "bG9naW4", rp_id: "terminal.example.ts.net", origin: here, user_verification: "required", handle: "aA", action: "login", timeout_ms: 60000 });
    return answer({ ok: true });
  });
  return sent;
}

const buf = (s: string) => new TextEncoder().encode(s).buffer;

describe("Sign-in keys on the screen", () => {
  it("base64url goes both ways without padding", async () => {
    const { b64u, unb64u } = await import("../src/keys");
    const b = new Uint8Array([0, 251, 255, 62, 63, 1]);
    expect(b64u(b)).toBe("APv_Pj8B");
    expect([...unb64u("APv_Pj8B")]).toEqual([...b]);
  });

  it("offers no tap when no key is kept, or at an address keys do not work at", async () => {
    (window as any).PublicKeyCredential = function () {};
    server([]);
    const { tapButtons } = await import("../src/keys");
    const none = tapButtons("schwab_limits", () => {});
    await tick();
    await tick();
    expect(none.querySelector("button")).toBeNull();
    vi.resetModules();
    server([{ id: 1, kind: "device" }], "https://terminal.example.ts.net");
    const k2 = await import("../src/keys");
    const elsewhere = k2.tapButtons("schwab_limits", () => {});
    await tick();
    await tick();
    expect(elsewhere.querySelector("button")).toBeNull();
  });

  it("a tap asks a challenge for its own action, and sends the browser's answer in place of the password", async () => {
    (window as any).PublicKeyCredential = function () {};
    const sent = server([{ id: 1, kind: "device" }]);
    let asked: any = null;
    vi.stubGlobal("navigator", {
      credentials: {
        get: async (o: any) => {
          asked = o.publicKey;
          return {
            id: "a2V5",
            response: { clientDataJSON: buf("cd"), authenticatorData: buf("ad"), signature: buf("sg"), userHandle: buf("jz-terminal-user") },
          };
        },
      },
    });
    const { tapButtons } = await import("../src/keys");
    const used: any[] = [];
    const el = tapButtons("reconcile:cash:me", (p) => void used.push(p));
    await tick();
    await tick();
    const b = el.querySelector("button") as HTMLButtonElement;
    expect(b.textContent).toBe("Use fingerprint or key");
    b.dispatchEvent(new Event("pointerenter"));
    await tick();
    b.click();
    await tick();
    await tick();
    expect(sent.filter((s) => s.path === "/api/keys/tap")).toEqual([{ path: "/api/keys/tap", body: { action: "reconcile:cash:me" } }]);
    expect(asked.rpId).toBe("terminal.example.ts.net");
    expect(asked.userVerification).toBe("required");
    expect(asked.allowCredentials).toHaveLength(1);
    expect(used).toEqual([{ key: { id: "a2V5", client_data: "Y2Q", auth_data: "YWQ", signature: "c2c", user_handle: "anotdGVybWluYWwtdXNlcg" } }]);
    expect(JSON.stringify(used)).not.toContain("password");
  });

  it("the Mac app signs through window.ipc and answers through window.__jztReply", async () => {
    server([{ id: 2, kind: "mac_app" }]);
    const posted: any[] = [];
    (window as any).ipc = {
      postMessage: (s: string) => {
        const m = JSON.parse(s);
        posted.push(m);
        const reply = m.jzt === "has" ? { ref: m.ref, has: true, id: "YXBw" } : { ref: m.ref, id: "YXBw", signature: "c2ln" };
        setTimeout(() => (window as any).__jztReply(reply), 0);
      },
    };
    const { tapButtons } = await import("../src/keys");
    const used: any[] = [];
    const el = tapButtons("schwab_trading_on", (p) => void used.push(p));
    for (let i = 0; i < 4; i++) await tick();
    const b = [...el.querySelectorAll("button")].find((x) => x.textContent === "Use Touch ID") as HTMLButtonElement;
    expect(b).toBeTruthy();
    b.click();
    for (let i = 0; i < 4; i++) await tick();
    const sign = posted.find((m) => m.jzt === "sign");
    expect(sign).toMatchObject({ purpose: "approve", action: "schwab_trading_on", challenge: "Y2hhbGxlbmdl", handle: "aGFuZGxl", origin: location.origin });
    expect(used).toEqual([{ key: { id: "YXBw", signature: "c2ln", challenge: "Y2hhbGxlbmdl" } }]);
  });

  it("every re-check password box has the tap beside it", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const cwd = (globalThis as any).process.cwd();
    const files = ["src/kalshi.ts", "src/pages/reconcile.ts", "src/pages/limits.ts", "src/pages/schwabticket.ts", "src/logins.ts", "src/pages/schwab.ts", "src/exitcard.ts"];
    let boxes = 0;
    for (const f of files) {
      const t: string = fs.readFileSync(`${cwd}/${f}`, "utf8");
      const n = (t.match(/autocomplete: "current-password"/g) ?? []).length;
      boxes += n;
      expect((t.match(/tapButtons\(/g) ?? []).length, f).toBe(n);
    }
    expect(boxes).toBe(8);
  });

  it("a failed tap at the login or a re-check says what to do, naming its own button", async () => {
    (window as any).PublicKeyCredential = function () {};
    server([{ id: 1, kind: "device" }]);
    let fail: unknown = new DOMException("closed", "NotAllowedError");
    vi.stubGlobal("navigator", { credentials: { get: () => Promise.reject(fail) } });
    const { signInButtons, tapButtons } = await import("../src/keys");
    const out = document.createElement("div");
    const login = signInButtons(location.origin, () => {}, out);
    (login.querySelector("button") as HTMLButtonElement).click();
    for (let i = 0; i < 6; i++) await tick();
    expect(out.textContent).toBe("No key was touched in time, or the browser's window was closed: press Fingerprint or key again.");
    fail = new DOMException("no", "SecurityError");
    (login.querySelector("button") as HTMLButtonElement).click();
    for (let i = 0; i < 6; i++) await tick();
    expect(out.textContent).toBe("The browser refused this address: keys work only at the terminal's HTTPS address, exactly as it is written.");
    fail = new DOMException("no", "NotAllowedError");
    const said = document.createElement("div");
    const t = tapButtons("schwab_limits", () => {}, said);
    for (let i = 0; i < 4; i++) await tick();
    (t.querySelector("button") as HTMLButtonElement).click();
    for (let i = 0; i < 6; i++) await tick();
    expect(said.textContent).toBe("No key was touched in time, or the browser's window was closed: press Use fingerprint or key again.");
  });

  it("the Mac app's failures at a re-check", async () => {
    server([{ id: 2, kind: "mac_app" }]);
    let reply: Record<string, unknown> = { error: "Touch ID was cancelled" };
    (window as any).ipc = {
      postMessage: (s: string) => {
        const m = JSON.parse(s);
        const r = m.jzt === "has" ? { has: true, id: "YXBw" } : reply;
        setTimeout(() => (window as any).__jztReply({ ref: m.ref, ...r }), 0);
      },
    };
    const { tapButtons } = await import("../src/keys");
    const said = document.createElement("div");
    const t = tapButtons("schwab_trading_on", () => {}, said);
    for (let i = 0; i < 4; i++) await tick();
    const b = [...t.querySelectorAll("button")].find((x) => x.textContent === "Use Touch ID") as HTMLButtonElement;
    b.click();
    for (let i = 0; i < 6; i++) await tick();
    expect(said.textContent).toBe("The Mac app said: Touch ID was cancelled");
    reply = {};
    b.click();
    for (let i = 0; i < 6; i++) await tick();
    expect(said.textContent).toBe("The Mac app gave no signature: press Use Touch ID again, and if macOS asks for the Mac's login password, allow it.");
  });
});
