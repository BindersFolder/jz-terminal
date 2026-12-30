/** The program's answers about bots, made up, for the tests of the screen. */
export function aBot(over: Record<string, any> = {}): any {
  return {
    id: 7,
    name: "QMVR over $5.00",
    said: "Hey bot, buy QMVR over 5 with a stop at 4.80",
    state: "draft",
    mode: "watch",
    message_id: 812,
    version: 1,
    day: "2026-12-28",
    rule: {
      watch: { stock: "QMVR", when: { over: "5.00" } },
      do: { act: "buy", not_over: "5.05", stop: { price: "4.80" }, times: 1 },
      until: [{ over: "5.60" }, { clock: "15:45" }],
      then: "sell",
      runs: "today",
      size: null,
      account: { mode: "paper" },
    },
    filled_in: ["do.not_over", "until.1"],
    lines: [
      { key: "watch", label: "Watch", parts: [{ t: "QMVR trades over $5.00" }], side: "now $4.91" },
      { key: "do", label: "Do", parts: [{ t: "Buy 80 shares " }, { t: "once, paying up to $5.05", filled: true }, { t: ". Stop $4.80" }] },
      { key: "until", label: "Until", parts: [{ t: "Over $5.60, " }, { t: "or 3:45 PM", filled: true }, { t: ". Then sell" }] },
      { key: "size", label: "How much", parts: [{ t: "$404, planned risk $20" }], side: "set by your risk per trade" },
    ],
    notes: ["The price is already over $5.00. It waits for the next time it crosses.", "Watches only, sends no order."],
    questions: [],
    runs: "Runs Mon Dec 28, until 3:45 PM",
    now_words: "",
    result: null,
    need: [],
    trades: 0,
    last: null,
    ...over,
  };
}

export const signal = (at: string, over: Record<string, any> = {}): any => ({ at, symbol: "QMVR", did: "bought", words: "Would have bought 80 at $5.05", trade: null, ...over });

export const aTrade = (over: Record<string, any> = {}): any => ({ shares: 80, in_price: "5.05", in_at: "2026-12-28T15:31:00Z", out_price: null, out_at: null, stop: "4.80", target: "5.60", state: "open", result: null, words: "Holding 80, now $5.21", ...over });

export interface Fake {
  now: string;
  problem: string | null;
  last_look: string | null;
  limit_hit: boolean;
  numbers: any;
  bots: any[];
  signals: Record<number, any[]>;
  /** Every request, "POST /api/bots/7/move" with its body. */
  sent: { to: string; body: any }[];
  /** Answers instead of the program: a status and data, or null for no answer. */
  instead: (to: string, body: any) => { status: number; data: any } | null | undefined | Promise<{ status: number; data: any } | null | undefined>;
  /** What typed words come back as. */
  read: (text: string, id: number | null) => any;
  other: Record<string, any>;
  fetch: (url: any, init?: any) => Promise<Response>;
  posts: () => { to: string; body: any }[];
}

export function botFake(bots: any[] = []): Fake {
  const f: Fake = {
    now: "2026-12-28T15:32:10Z",
    problem: null,
    last_look: "2026-12-28T15:32:09Z",
    limit_hit: false,
    numbers: { money: "2000", risk: "20", day_loss: "60", at_once: 3, set: true, suggested: { risk: "20", day_loss: "60" } },
    bots,
    signals: {},
    sent: [],
    instead: () => undefined,
    read: () => ({ kind: "none", bot: null, words: "" }),
    other: {},
    posts: () => f.sent.filter((s) => s.to.startsWith("POST")),
    fetch: async (url, init = {}) => {
      const path = String(url);
      const to = `${init.method ?? "GET"} ${path}`;
      const body = init.body ? JSON.parse(init.body) : undefined;
      f.sent.push({ to, body });
      const own = await f.instead(to, body);
      if (own === null) throw new TypeError("no answer");
      const { status, data } = own ?? answer(to, body);
      return { status, ok: status < 300, headers: new Headers(), json: async () => JSON.parse(JSON.stringify(data)), text: async () => JSON.stringify(data) } as unknown as Response;
    },
  };
  const view = () => ({ now: f.now, last_look: f.last_look, problem: f.problem, numbers: f.numbers, today: { in_use: "404.00", planned_risk: "20.00", result: "12.80", limit_hit: f.limit_hit }, bots: f.bots });
  const old = { status: 409, data: { error: "This rule was changed meanwhile. Look at it again." } };
  function answer(to: string, body: any): { status: number; data: any } {
    if (to === "GET /api/bots") return { status: 200, data: view() };
    if (to === "POST /api/bots/words") return { status: 200, data: f.read(body.text, body.bot_id) };
    if (to === "POST /api/bots/numbers") {
      f.numbers = { ...body, set: true };
      for (const b of f.bots) b.need = [];
      return { status: 200, data: { numbers: f.numbers } };
    }
    const m = /^(GET|POST) \/api\/bots\/(\d+)(?:\/(\w+))?$/.exec(to);
    const b = m && f.bots.find((x) => x.id === Number(m[2]));
    if (m && !b) return { status: 404, data: { error: "There is no such bot." } };
    if (b && m![1] === "GET") return { status: 200, data: { bot: b, signals: f.signals[b.id] ?? [] } };
    if (b && body.version !== b.version) return old;
    if (b && m![3] === "rule") {
      Object.assign(b, { rule: body.rule, version: b.version + 1, lines: b.lines.map((l: any) => (l.key === "do" ? { ...l, parts: [{ t: `Buy, paying up to $${body.rule.do.not_over}. Stop $${body.rule.do.stop?.price}` }] } : l)) });
      return { status: 200, data: { bot: b } };
    }
    if (b && m![3] === "move") {
      if (body.to === "on" && b.need.length) return { status: 409, data: { error: "Type your risk a trade first.", need: b.need } };
      if (body.to === "gone") {
        f.bots = f.bots.filter((x) => x !== b);
        return { status: 200, data: { bot: { ...b, state: "gone" } } };
      }
      if (body.to === "copy") {
        const copy = aBot({ id: 90, name: b.name, message_id: null });
        f.bots = [copy, ...f.bots];
        return { status: 200, data: { bot: copy } };
      }
      Object.assign(b, { state: body.to, now_words: body.to === "on" ? "Waiting, now $4.91" : body.to === "paused" ? "Paused" : "Ended" });
      return { status: 200, data: { bot: b } };
    }
    for (const [k, data] of Object.entries(f.other)) if (path0(to).startsWith(k)) return { status: 200, data };
    return { status: 200, data: {} };
  }
  const path0 = (to: string) => to.slice(to.indexOf(" ") + 1);
  return f;
}
