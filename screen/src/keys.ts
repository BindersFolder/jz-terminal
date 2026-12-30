import { get, post, errorOf } from "./api";
import { h, note } from "./ui";

export type Proof = { password?: string; key?: Record<string, string> };

export const b64u = (b: ArrayBuffer | Uint8Array): string => {
  const u = b instanceof Uint8Array ? b : new Uint8Array(b);
  let s = "";
  for (const c of u) s += String.fromCharCode(c);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};

export const unb64u = (s: string): Uint8Array<ArrayBuffer> => {
  const t = atob(s.replace(/-/g, "+").replace(/_/g, "/"));
  const u = new Uint8Array(new ArrayBuffer(t.length));
  for (let i = 0; i < t.length; i++) u[i] = t.charCodeAt(i);
  return u;
};

export const passkeysHere = (origin: string | null | undefined): boolean =>
  !!origin && typeof window !== "undefined" && "PublicKeyCredential" in window && location.origin === origin;

type Ipc = { postMessage(s: string): void };
const ipc = (): Ipc | null => ((window as any).ipc && typeof (window as any).ipc.postMessage === "function" ? (window as any).ipc : null);
export const inMacApp = (): boolean => ipc() !== null;
let nextRef = 0;
const waiting = new Map<number, (v: any) => void>();
(window as any).__jztReply = (v: any) => {
  const f = waiting.get(Number(v?.ref));
  if (f) {
    waiting.delete(Number(v.ref));
    f(v);
  }
};

export function askApp(msg: Record<string, unknown>, ms = 60_000): Promise<any> {
  const i = ipc();
  if (!i) return Promise.reject(new Error("not in the Mac app"));
  const ref = ++nextRef;
  return new Promise((ok, no) => {
    const t = setTimeout(() => {
      waiting.delete(ref);
      no(new Error("the Mac app did not answer"));
    }, ms);
    waiting.set(ref, (v) => {
      clearTimeout(t);
      if (v?.error) no(Object.assign(new Error(String(v.error)), { name: "MacAppError" }));
      else ok(v);
    });
    i.postMessage(JSON.stringify({ jzt: msg.jzt, ref, ...msg }));
  });
}

let appKey: Promise<string | null> | null = null;
export function appHasKey(): Promise<string | null> {
  if (!ipc()) return Promise.resolve(null);
  appKey ??= askApp({ jzt: "has", origin: location.origin }, 3000)
    .then((v) => (v?.has && typeof v.id === "string" ? v.id : null))
    .catch(() => null);
  return appKey;
}

type Challenge = { challenge: string; rp_id: string; origin: string; handle: string; action: string; allow?: string[]; user_verification?: string; timeout_ms: number };

// Pre-fetch challenge so Safari opens the WebAuthn prompt synchronously from the click.
function ready(fetch: () => Promise<Challenge>) {
  let got: { c: Challenge; at: number } | null = null;
  let pending: Promise<Challenge> | null = null;
  const load = () =>
    (pending ??= fetch()
      .then((c) => {
        got = { c, at: Date.now() };
        return c;
      })
      .finally(() => (pending = null)));
  return {
    warm: () => void load().catch(() => {}),
    take: async (): Promise<Challenge> => {
      const g = got as { c: Challenge; at: number } | null;
      got = null;
      if (g && Date.now() - g.at < 50_000) return g.c;
      return load().then((c) => ((got = null), c));
    },
  };
}

const challenge = async (path: string, body: unknown): Promise<Challenge> => {
  const r = await post(path, body);
  const e = errorOf(r);
  if (e) throw new Error(e);
  return r.data;
};

async function passkeyTap(c: Challenge): Promise<Record<string, string>> {
  const cred = (await navigator.credentials.get({
    publicKey: {
      challenge: unb64u(c.challenge),
      rpId: c.rp_id,
      allowCredentials: (c.allow ?? []).map((id) => ({ type: "public-key" as const, id: unb64u(id) })),
      userVerification: (c.user_verification ?? "required") as UserVerificationRequirement,
      timeout: c.timeout_ms,
    },
  })) as PublicKeyCredential | null;
  if (!cred) throw new Error("no key was used");
  const r = cred.response as AuthenticatorAssertionResponse;
  const key: Record<string, string> = {
    id: cred.id,
    client_data: b64u(r.clientDataJSON),
    auth_data: b64u(r.authenticatorData),
    signature: b64u(r.signature),
  };
  if (r.userHandle) key.user_handle = b64u(r.userHandle);
  return key;
}

async function appTap(c: Challenge, purpose: string): Promise<Record<string, string>> {
  const v = await askApp({ jzt: "sign", origin: c.origin, purpose, action: c.action, challenge: c.challenge, handle: c.handle });
  if (typeof v?.signature !== "string" || typeof v?.id !== "string") throw new Error("the Mac app gave no signature");
  return { id: v.id, signature: v.signature, challenge: c.challenge };
}

export function why(e: unknown, again: string, adding = false): string {
  const n = (e as any)?.name;
  const m = String((e as any)?.message ?? e);
  if (n === "NotAllowedError" || n === "AbortError" || m === "no key was used" || m === "no key was made")
    return `No key was touched in time, or the browser's window was closed: press ${again} again.`;
  if (n === "InvalidStateError")
    return adding ? "This key is already added: use another key, or remove the old one first." : `The browser refused this key: press ${again} again.`;
  if (n === "NotSupportedError")
    return adding
      ? "This browser cannot make this kind of key: use Safari or Chrome at the terminal's address."
      : "This browser cannot use this kind of key: use Safari or Chrome at the terminal's address.";
  if (n === "SecurityError") return "The browser refused this address: keys work only at the terminal's HTTPS address, exactly as it is written.";
  if (m === "the Mac app gave no key" || m === "the Mac app gave no signature")
    return `${m[0].toUpperCase()}${m.slice(1)}: press ${again} again, and if macOS asks for the Mac's login password, allow it.`;
  if (m === "the Mac app did not answer") return `The Mac app did not answer: press ${again} again.`;
  if (n === "MacAppError") return `The Mac app said: ${m}`;
  return m;
}

type Kept = { passkeys: number; app: number; here: string | null };
let kept: Promise<Kept> | null = null;
export function keysKept(again = false): Promise<Kept> {
  if (again || !kept)
    kept = get("/api/keys").then((r) => {
      const ks: any[] = r.data?.keys ?? [];
      return { passkeys: ks.filter((k) => k.kind !== "mac_app").length, app: ks.filter((k) => k.kind === "mac_app").length, here: r.data?.here ?? null };
    });
  return kept;
}

export function tapButtons(action: string, use: (p: Proof) => Promise<unknown> | unknown, out?: HTMLElement): HTMLElement {
  const wrap = h("span", { class: "taps" });
  const said = (e: unknown, words: string) => out?.replaceChildren(note(why(e, words), "bad"));
  const make = (words: string, tap: (c: Challenge) => Promise<Record<string, string>>) => {
    const c = ready(() => challenge("/api/keys/tap", { action }));
    const b = h("button", { type: "button", class: "mini tap" }, words) as HTMLButtonElement;
    for (const ev of ["pointerenter", "focus", "touchstart"]) b.addEventListener(ev, c.warm, { passive: true });
    b.addEventListener("click", async () => {
      b.disabled = true;
      try {
        await use({ key: await tap(await c.take()) });
      } catch (e) {
        said(e, words);
      } finally {
        b.disabled = false;
      }
    });
    return b;
  };
  void (async () => {
    const k = await keysKept().catch(() => null);
    if (!k) return;
    // A passkey works only in a browser; the app has Touch ID.
    if (k.passkeys && !inMacApp() && passkeysHere(k.here)) wrap.append(" ", make("Use fingerprint or key", passkeyTap));
    if (k.app && (await appHasKey())) wrap.append(" ", make("Use Touch ID", (c) => appTap(c, "approve")));
  })();
  return wrap;
}

export function signInButtons(httpsAddress: string, done: () => void, out: HTMLElement): HTMLElement {
  const wrap = h("div", { class: "row taps" });
  const make = (words: string, tap: (c: Challenge) => Promise<Record<string, string>>) => {
    const c = ready(() => challenge("/api/login/key/begin", {}));
    const b = h("button", { type: "button" }, words) as HTMLButtonElement;
    for (const ev of ["pointerenter", "focus", "touchstart"]) b.addEventListener(ev, c.warm, { passive: true });
    b.addEventListener("click", async () => {
      b.disabled = true;
      try {
        const r = await post("/api/login/key", { key: await tap(await c.take()) });
        const e = errorOf(r);
        if (e) return out.replaceChildren(note(e, "bad"));
        done();
      } catch (e) {
        out.replaceChildren(note(why(e, words), "bad"));
      } finally {
        b.disabled = false;
      }
    });
    return b;
  };
  if (!inMacApp() && passkeysHere(httpsAddress)) wrap.append(make("Fingerprint or key", passkeyTap));
  void appHasKey().then((id) => id && wrap.append(" ", make("Touch ID", (c) => appTap(c, "signin"))));
  return wrap;
}

export async function makeKey(kind: "passkey" | "mac_app", begin: any): Promise<Record<string, unknown>> {
  if (kind === "mac_app") {
    const v = await askApp({ jzt: "enroll", origin: begin.origin, purpose: "enroll", action: begin.action, challenge: begin.challenge, handle: begin.handle });
    if (typeof v?.public_key !== "string" || typeof v?.signature !== "string") throw new Error("the Mac app gave no key");
    return { public_key: v.public_key, signature: v.signature, challenge: begin.challenge };
  }
  const cred = (await navigator.credentials.create({
    publicKey: {
      challenge: unb64u(begin.challenge),
      rp: { id: begin.rp_id, name: "JZ Terminal" },
      user: { id: unb64u(begin.user_id), name: "JZ Terminal", displayName: "JZ Terminal" },
      pubKeyCredParams: [{ type: "public-key", alg: -7 }],
      authenticatorSelection: { residentKey: "required", requireResidentKey: true, userVerification: "required" },
      attestation: "none",
      excludeCredentials: (begin.exclude ?? []).map((id: string) => ({ type: "public-key" as const, id: unb64u(id) })),
      timeout: begin.timeout_ms,
    },
  })) as PublicKeyCredential | null;
  if (!cred) throw new Error("no key was made");
  const r = cred.response as AuthenticatorAttestationResponse;
  return {
    client_data: b64u(r.clientDataJSON),
    attestation: b64u(r.attestationObject),
    transports: typeof r.getTransports === "function" ? r.getTransports() : [],
    attachment: (cred as any).authenticatorAttachment ?? null,
  };
}

export const whyNot = why;
