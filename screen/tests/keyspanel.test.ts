import { afterEach, describe, expect, it, vi } from "vitest";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.resetModules();
  delete (window as any).ipc;
  delete (window as any).PublicKeyCredential;
  document.body.innerHTML = "";
});

const tick = async (n = 6) => {
  for (let i = 0; i < n; i++) await new Promise((r) => setTimeout(r, 0));
};
const buf = (s: string) => new TextEncoder().encode(s).buffer;
const BEGIN = { challenge: "Y2g", rp_id: "terminal.example.ts.net", origin: location.origin, user_id: "dQ", exclude: [], handle: "aA", action: "keys_add", timeout_ms: 60000 };

type Answers = Record<string, { status?: number; body: unknown } | undefined>;
function server(answers: Answers = {}, keys: any[] = []) {
  const sent: { path: string; body: any }[] = [];
  vi.stubGlobal("fetch", async (path: string, init: RequestInit = {}) => {
    const body = init.body ? JSON.parse(String(init.body)) : null;
    sent.push({ path, body });
    const a = answers[path];
    if (a) return new Response(JSON.stringify(a.body), { status: a.status ?? 200 });
    const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
    if (path === "/api/keys") return ok({ keys, max: 10, here: location.origin });
    if (path === "/api/keys/add/begin") return ok(BEGIN);
    if (path === "/api/keys/add/finish") return ok({ saved: true, id: 8, name: "Mac", kind_words: "this device", cred_id: "aWQ" });
    return ok({ ok: true });
  });
  return sent;
}

const browser = () => ((window as any).PublicKeyCredential = function () {});
const made = () => ({
  id: "aWQ",
  response: { clientDataJSON: buf("cd"), attestationObject: buf("at"), getTransports: () => ["internal"] },
  authenticatorAttachment: "platform",
});
const byWords = (root: ParentNode, words: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === words) as HTMLButtonElement | undefined;
const text = (root: Element) => root.textContent ?? "";
const LOCK_WORDS = "Wrong screen password: five wrong tries in a row, here, at the login or with a key, lock it for a minute, and each wrong try after that doubles the lock, up to an hour.";

async function panel() {
  const { keysPanel } = await import("../src/pages/setup");
  const p = keysPanel();
  document.body.append(p);
  await tick();
  return p;
}

async function stepTwo(p: HTMLElement, name = "Mac") {
  (p.querySelector('[aria-label="Key name"]') as HTMLInputElement).value = name;
  (p.querySelector('[aria-label="Screen password to add a key"]') as HTMLInputElement).value = "pw-123456789";
  byWords(p, "Add key")!.click();
  await tick();
  return p.querySelector("button.key-go") as HTMLButtonElement;
}

describe("adding a key: the two steps", () => {
  it("starts on step 1 with no step-2 button", async () => {
    browser();
    server();
    const p = await panel();
    expect(p.querySelector(".key-steps")).toBeNull();
    expect(p.querySelector("button.key-go")).toBeNull();
  });

  it("after Add key the form gives way to one big focused button with the minute counting down", async () => {
    browser();
    server();
    const p = await panel();
    const go = await stepTwo(p);
    expect(go.textContent).toBe("Step 2 of 2: click here, then touch your key");
    expect(document.activeElement).toBe(go);
    expect(p.querySelector('[aria-label="Key name"]')).toBeNull();
    expect(p.querySelectorAll("button.key-go")).toHaveLength(1);
    expect(text(p.querySelector(".key-left")!)).toBe("60 s left");
    expect(byWords(p, "Cancel")).toBeTruthy();
  });

  it("the Mac app's big button names the Touch ID sensor", async () => {
    server();
    (window as any).ipc = { postMessage: () => {} };
    const p = await panel();
    (p.querySelector('[aria-label="Key kind"]') as HTMLSelectElement).value = "mac_app";
    const go = await stepTwo(p);
    expect(go.textContent).toBe("Step 2 of 2: click here, then touch the Touch ID sensor");
  });

  it("counts down, and after the minute goes back to step 1 by itself", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    browser();
    server();
    const p = await panel();
    await stepTwo(p);
    vi.advanceTimersByTime(15_000);
    expect(text(p.querySelector(".key-left")!)).toBe("45 s left");
    vi.advanceTimersByTime(45_000);
    expect(p.querySelector("button.key-go")).toBeNull();
    expect(text(p)).toContain("That took more than a minute. Press Add key again.");
    expect(byWords(p, "Add key")).toBeTruthy();
    expect(p.querySelector('[aria-label="Key name"]')).toBeTruthy();
  });

  it("Cancel goes back to step 1", async () => {
    browser();
    server();
    const p = await panel();
    await stepTwo(p);
    byWords(p, "Cancel")!.click();
    expect(p.querySelector("button.key-go")).toBeNull();
    expect(byWords(p, "Add key")).toBeTruthy();
  });

  it("the browser's prompt opens in the click's own turn, and the page says it is waiting", async () => {
    browser();
    server();
    let answer: (v: unknown) => void = () => {};
    const create = vi.fn(() => new Promise((ok) => (answer = ok)));
    vi.stubGlobal("navigator", { credentials: { create } });
    const p = await panel();
    const go = await stepTwo(p);
    go.click();
    expect(create).toHaveBeenCalledTimes(1);
    expect(text(p)).toContain("Waiting for your key: look for the browser's own window");
    answer(made());
    await tick();
    expect(text(p)).toContain("Added: Mac");
  });

  it("the Mac app is asked in the click's own turn, and the page waits for Touch ID", async () => {
    server();
    const posted = vi.fn();
    (window as any).ipc = { postMessage: posted };
    const p = await panel();
    (p.querySelector('[aria-label="Key kind"]') as HTMLSelectElement).value = "mac_app";
    const go = await stepTwo(p);
    posted.mockClear();
    go.click();
    expect(posted).toHaveBeenCalledTimes(1);
    expect(JSON.parse(posted.mock.calls[0][0]).jzt).toBe("enroll");
    expect(text(p)).toContain("Waiting for Touch ID");
  });

  it("the source calls makeKey in the click handler before any await (the click-to-prompt rule)", async () => {
    const fs: any = await import(/* @vite-ignore */ "node:" + "fs");
    const t: string = fs.readFileSync(`${(globalThis as any).process.cwd()}/src/pages/setup.ts`, "utf8");
    const handler = t.slice(t.indexOf('go.addEventListener("click"'));
    const body = handler.slice(0, handler.indexOf("makeKey("));
    expect(body).not.toMatch(/\bawait\b|async/);
  });
});

describe("adding a key: every failure says what to do", () => {
  it("a wrong password, said where the form is, the box emptied and focused", async () => {
    browser();
    server({ "/api/keys/add/begin": { status: 403, body: { error: "wrong password" } } });
    const p = await panel();
    await stepTwo(p);
    expect(text(p.querySelector(".key-add")!)).toContain(LOCK_WORDS);
    const pw = p.querySelector('[aria-label="Screen password to add a key"]') as HTMLInputElement;
    expect(pw.value).toBe("");
    expect(document.activeElement).toBe(pw);
  });

  it("the tries left are read from the answer when the server gives them, with the lock's real rule", async () => {
    const { passwordWords } = await import("../src/pages/setup");
    const rule = "five wrong tries in a row, here, at the login or with a key, lock it for a minute, and each wrong try after that doubles the lock, up to an hour.";
    expect(passwordWords("wrong password, 2 tries left; nothing changed")).toBe(`Wrong screen password: 2 tries left; ${rule}`);
    expect(passwordWords("wrong password, 1 try left; nothing changed")).toBe(`Wrong screen password: 1 try left; ${rule}`);
    expect(passwordWords("wrong password; no tries left: the password is locked for a while; nothing changed")).toBe(
      "Wrong screen password: no tries left. It is locked for a minute, and each wrong try after that doubles the lock, up to an hour.",
    );
    expect(passwordWords("wrong password")).toBe(LOCK_WORDS);
    expect(passwordWords("too many wrong tries; try again in 41 seconds")).toBe("too many wrong tries; try again in 41 seconds");
  });

  const browserSays = async (err: unknown, words: string) => {
    browser();
    server();
    vi.stubGlobal("navigator", { credentials: { create: () => Promise.reject(err) } });
    const p = await panel();
    (await stepTwo(p)).click();
    await tick();
    expect(text(p.querySelector(".key-add")!)).toContain(words);
    expect(byWords(p, "Add key")).toBeTruthy();
  };

  it("the browser's window closed or timed out", () =>
    browserSays(new DOMException("timed out or not allowed", "NotAllowedError"), "No key was touched in time, or the browser's window was closed: press Add key again."));
  it("a key already added", () => browserSays(new DOMException("excluded", "InvalidStateError"), "This key is already added: use another key, or remove the old one first."));
  it("a browser that cannot make the key", () =>
    browserSays(new DOMException("no", "NotSupportedError"), "This browser cannot make this kind of key: use Safari or Chrome at the terminal's address."));
  it("a browser that refuses the address", () =>
    browserSays(new DOMException("no", "SecurityError"), "The browser refused this address: keys work only at the terminal's HTTPS address, exactly as it is written."));

  it("a finish the server refuses shows its words", async () => {
    browser();
    server({ "/api/keys/add/finish": { status: 400, body: { error: "the answer came after its 60 seconds; no key was added" } } });
    vi.stubGlobal("navigator", { credentials: { create: async () => made() } });
    const p = await panel();
    (await stepTwo(p)).click();
    await tick();
    expect(text(p.querySelector(".key-add")!)).toContain("the answer came after its 60 seconds; no key was added. Press Add key again.");
  });

  const appSays = async (reply: Record<string, unknown>, words: string) => {
    server();
    (window as any).ipc = {
      postMessage: (s: string) => {
        const m = JSON.parse(s);
        setTimeout(() => (window as any).__jztReply({ ref: m.ref, ...reply }), 0);
      },
    };
    const p = await panel();
    (p.querySelector('[aria-label="Key kind"]') as HTMLSelectElement).value = "mac_app";
    (await stepTwo(p)).click();
    await tick();
    expect(text(p.querySelector(".key-add")!)).toContain(words);
  };

  it("the Mac app's own words", () => appSays({ error: "Touch ID was cancelled" }, "The Mac app said: Touch ID was cancelled"));
  it("the Mac app gave no key", () =>
    appSays({ ok: true }, "The Mac app gave no key: press Add key again, and if macOS asks for the Mac's login password, allow it."));

  it("a wrong password on Remove or Save is said in its own row, beside its box, emptied and focused", async () => {
    browser();
    server(
      { "/api/keys/remove": { status: 403, body: { error: "wrong password" } }, "/api/keys/switch": { status: 403, body: { error: "wrong password" } } },
      [{ id: 7, name: "Yubi", kind: "security_key", kind_words: "security key", added: "2026-12-02T15:00:00Z", signed: true }],
    );
    const p = await panel();
    byWords(p, "Remove")!.click();
    const rm = p.querySelector('[aria-label="Screen password to remove Yubi"]') as HTMLInputElement;
    rm.value = "typo";
    [...p.querySelectorAll("button")].filter((b) => b.textContent === "Remove").pop()!.click();
    await tick();
    expect(text(rm.closest("td")!)).toContain(LOCK_WORDS);
    expect(rm.value).toBe("");
    expect(document.activeElement).toBe(rm);
    const q = await panel();
    byWords(q, "Touch alone")!.click();
    const sw = q.querySelector('[aria-label="Screen password to change Yubi"]') as HTMLInputElement;
    sw.value = "typo";
    byWords(q, "Save")!.click();
    await tick();
    expect(text(sw.closest("td")!)).toContain(LOCK_WORDS);
    expect(sw.value).toBe("");
    expect(document.activeElement).toBe(sw);
  });
});

describe("after a key is added", () => {
  const adds = async (row: Record<string, unknown>, finish: Record<string, unknown>) => {
    browser();
    let keys: any[] = [];
    vi.stubGlobal("navigator", { credentials: { create: async () => made() } });
    vi.stubGlobal("fetch", async (path: string) => {
      const ok = (v: unknown) => new Response(JSON.stringify(v), { status: 200 });
      if (path === "/api/keys") return ok({ keys, max: 10, here: location.origin });
      if (path === "/api/keys/add/begin") return ok(BEGIN);
      if (path === "/api/keys/add/finish") {
        keys = [{ id: 8, added: "2026-12-02T15:00:00Z", last_used: null, touch_ok_signin: false, touch_ok_approve: false, signed: true, ...row }];
        return ok({ saved: true, id: 8, cred_id: "aWQ", ...finish });
      }
      return ok({});
    });
    const p = await panel();
    (await stepTwo(p, String(finish.name))).click();
    await tick(12);
    return p;
  };

  it("says it plainly, and opens the new key's two switches with what each means", async () => {
    const p = await adds({ name: "MacBook", kind: "device", kind_words: "this device" }, { name: "MacBook", kind_words: "this device" });
    expect(text(p)).toContain("Added: MacBook. Try it: log out and press Fingerprint or key on the login page.");
    expect(p.querySelector(".key-add .note.good")).toBeTruthy();
    const row = p.querySelector("table.keys tr")!;
    expect(row.querySelectorAll('input[type="checkbox"]')).toHaveLength(2);
    expect(text(row)).toContain("Touch alone to sign in (no PIN)");
    expect(text(row)).toContain("Touch alone to approve (no PIN)");
    expect(text(row)).not.toContain("Touch alone is OFF");
  });

  it("a security key with its PIN says a touch alone is off", async () => {
    const p = await adds({ name: "Yubi", kind: "security_key", kind_words: "security key" }, { name: "Yubi", kind_words: "security key" });
    expect(text(p.querySelector("table.keys tr")!)).toContain("Touch alone is OFF.");
  });
});

describe("the kinds offered", () => {
  const kinds = (p: HTMLElement) => [...p.querySelectorAll('[aria-label="Key kind"] option')].map((o) => o.textContent);

  it("in the Mac app, only the app's Touch ID, and where the other kinds are added", async () => {
    server();
    (window as any).ipc = { postMessage: () => {} };
    const p = await panel();
    expect(kinds(p)).toEqual(["The Mac app's Touch ID"]);
    expect(text(p)).toContain(`Add browser passkeys or YubiKeys from Safari/Chrome at ${location.origin}.`);
  });

  it("in a browser, a passkey, and where the browser may keep it", async () => {
    browser();
    server();
    const p = await panel();
    expect(kinds(p)).toEqual(["This device or a security key"]);
    expect(text(p)).toContain("Touch ID, YubiKey or phone passkey.");
  });
});

describe("Setup: a refused password is not a logout", () => {
  const off = { status: 500, body: { error: "not in this test" } };
  const setupPage = async (answers: Answers) => {
    browser();
    server({ "/api/setup/status": { body: { may_send_secrets: true, news_providers: [], logins: {} } }, "/api/setup/claude": off, "/api/setup/pack": off, "/api/setup/schwab": off, "/api/schwab/ticket/trading": off, ...answers });
    const { setup } = await import("../src/pages/setup");
    const root = document.createElement("div");
    document.body.append(root);
    await setup(root);
    await tick();
    return root;
  };
  const box = (root: ParentNode, label: string) => root.querySelector(`[aria-label="${label}"]`) as HTMLInputElement;
  const watchLogout = () => {
    const seen = { n: 0 };
    const f = () => seen.n++;
    window.addEventListener("station:logged-out", f);
    return { seen, stop: () => window.removeEventListener("station:logged-out", f) };
  };

  it("a wrong password on Add key: said by its box, the box emptied and focused, nothing else redrawn", async () => {
    const root = await setupPage({ "/api/keys/add/begin": { status: 403, body: { error: "wrong password" } } });
    box(root, "Bot token").value = "half-typed token";
    box(root, "New password").value = "half a new pass";
    const panels = [...root.children];
    const keys = root.querySelector(".key-add")!;
    const w = watchLogout();
    box(root, "Key name").value = "Yubi";
    box(root, "Screen password to add a key").value = "a typo";
    byWords(root, "Add key")!.click();
    await tick();
    w.stop();
    expect(w.seen.n).toBe(0);
    expect(text(keys)).toContain(LOCK_WORDS);
    expect(box(root, "Screen password to add a key").value).toBe("");
    expect(document.activeElement).toBe(box(root, "Screen password to add a key"));
    expect(box(root, "Bot token").value).toBe("half-typed token");
    expect(box(root, "New password").value).toBe("half a new pass");
    expect(box(root, "Key name").value).toBe("Yubi");
    expect([...root.children]).toEqual(panels);
    expect(panels.every((p) => p.isConnected)).toBe(true);
    expect(keys.isConnected).toBe(true);
  });

  it("a wrong current password on the password change: said, the box focused, the other boxes kept", async () => {
    const root = await setupPage({ "/api/setup/password/change": { status: 403, body: { error: "the current password is wrong" } } });
    box(root, "Bot token").value = "half-typed token";
    box(root, "Key name").value = "Yubi";
    const panels = [...root.children];
    const w = watchLogout();
    box(root, "Current password").value = "a typo";
    box(root, "New password").value = "new-pw-1234567";
    box(root, "New password again").value = "new-pw-1234567";
    byWords(root, "Change the password")!.click();
    await tick();
    w.stop();
    expect(w.seen.n).toBe(0);
    expect(text(root)).toContain("the current password is wrong");
    expect(document.activeElement).toBe(box(root, "Current password"));
    expect(box(root, "Bot token").value).toBe("half-typed token");
    expect(box(root, "Key name").value).toBe("Yubi");
    expect([...root.children]).toEqual(panels);
  });

  it("SCHWAB TRADING on, refused: the same box, emptied and focused, the panel not read again", async () => {
    const root = await setupPage({ "/api/schwab/ticket/trading": { body: { on: false } } });
    const panel = [...root.querySelectorAll("section, .panel")].find((p) => p.querySelector("h2")?.textContent?.startsWith("SCHWAB TRADING")) as HTMLElement;
    server({ "/api/schwab/ticket/trading": { status: 403, body: { error: "wrong password" } } });
    box(root, "Bot token").value = "half-typed token";
    const pw = panel.querySelector('input[type="password"]') as HTMLInputElement;
    pw.value = "a typo";
    const w = watchLogout();
    byWords(panel, "Turn on")!.click();
    await tick();
    w.stop();
    expect(w.seen.n).toBe(0);
    expect(text(panel)).toContain("wrong password");
    expect(pw.isConnected).toBe(true);
    expect(pw.value).toBe("");
    expect(document.activeElement).toBe(pw);
    expect(box(root, "Bot token").value).toBe("half-typed token");
  });

  it("Kalshi Live on, refused: the half-typed limits kept, the box emptied and focused", async () => {
    browser();
    const VIEW = { set: true, site: "live", live_on: false, balance: "$1", positions: [], orders: [], limits: { per_order_cents: 1000, total_cents: 5000, daily_loss_cents: 2000 }, mine: [], stops: [], read_at: "2026-11-28T20:00:00Z" };
    const sent = server({ "/api/kalshi": { body: VIEW }, "/api/kalshi/prices": { body: { quotes: {}, index: {} } }, "/api/kalshi/live": { status: 403, body: { error: "wrong password" } } });
    const { kalshiPage } = await import("../src/kalshi");
    const root = document.createElement("div");
    document.body.append(root);
    await kalshiPage(root);
    await tick();
    const per = root.querySelector('[aria-label="Per order $"]') as HTMLInputElement;
    per.value = "7";
    const pw = root.querySelector('input[aria-label="Screen password"]') as HTMLInputElement;
    pw.value = "a typo";
    const reads = sent.filter((s) => s.path === "/api/kalshi").length;
    const w = watchLogout();
    byWords(root, "Turn on")!.click();
    await tick();
    w.stop();
    expect(w.seen.n).toBe(0);
    expect(sent.filter((s) => s.path === "/api/kalshi").length).toBe(reads);
    expect(text(root)).toContain("wrong password");
    expect(per.isConnected && per.value).toBe("7");
    expect(pw.value).toBe("");
    expect(document.activeElement).toBe(pw);
  });

  it("a session that has ended (401) still logs the page out at once, from the same boxes", async () => {
    for (const path of ["/api/keys/add/begin", "/api/keys/remove", "/api/setup/password/change"]) {
      vi.resetModules();
      const root = await setupPage({ [path]: { status: 401, body: { error: "log in first" } } });
      const w = watchLogout();
      const { post } = await import("../src/api");
      await post(path, {});
      w.stop();
      expect(w.seen.n, path).toBe(1);
      root.remove();
    }
    const root = await setupPage({ "/api/keys/add/begin": { status: 401, body: { error: "log in first" } } });
    const w = watchLogout();
    box(root, "Key name").value = "Yubi";
    box(root, "Screen password to add a key").value = "anything";
    byWords(root, "Add key")!.click();
    await tick();
    w.stop();
    expect(w.seen.n).toBe(1);
  });
});
