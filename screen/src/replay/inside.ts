// What had traded inside a candle by a moment: from the recorded seconds and minutes under it where there are any,
// else a repeatable guess. Trades recorded with REC come before both and are read in engine.ts.

import { errorOf, get } from "../api";
import { isHistory, type ReplayBar, type ReplayDetail, type Span } from "./engine";
import { guessSeconds, stepsOf, type PathBar, type Steps } from "./minute-path";

type Row = [time: number, open: number, high: number, low: number, close: number, volume: number];
/** Seconds a piece of each kind covers: half an hour of seconds, a day of minutes. */
const PIECE = { 1: 1800, 60: 86400 } as const;
type Step = keyof typeof PIECE;
/** From 1D up a candle holds futures sessions, which open six hours before its own midnight. */
const EVENING = 6 * 3600;
const MOST_STEPS = 3600;

const toBar = ([time, open, high, low, close, volume]: Row): PathBar => ({ time, open, high, low, close, volume });

function joined(bar: ReplayBar, parts: PathBar[]): ReplayBar | null {
  if (!parts.length) return null;
  const out: ReplayBar = { ...bar, open: parts[0].open, high: -Infinity, low: Infinity, close: parts[parts.length - 1].close, volume: 0 };
  for (const p of parts) {
    out.high = Math.max(out.high, p.high);
    out.low = Math.min(out.low, p.low);
    out.volume += p.volume;
  }
  return out;
}

export class Inside {
  private pieces = new Map<string, Row[] | Promise<void> | null>();
  private market: string | null;
  private minutely: boolean;
  private steps: Steps;
  private path: { bar: ReplayBar; from: number; to: number; rows: PathBar[]; each: number } | null = null;
  private minute: { row: Row; rows: PathBar[] } | null = null;
  private sum: { key: string; bar: PathBar[] } | null = null;

  constructor(private r: ReplayDetail) {
    this.market = isHistory(r) && r.symbol.endsWith("-FUT") ? r.symbol.slice(0, -4) : null;
    this.minutely = r.bar_size === "1m";
    this.steps = stepsOf(this.market ?? r.symbol, r.bars);
  }

  /** When candle `s` traded, in seconds: `[from, to)`. */
  private traded(s: Span): [number, number] {
    const back = /[DWM]$/.test(this.r.bar_size) ? EVENING : 0;
    return [s.start / 1000 - back, s.closeAt / 1000 - back];
  }

  private piece(step: Step, at: number) {
    return this.pieces.get(`${step}:${Math.floor(at / PIECE[step])}`);
  }
  private ask(step: Step, at: number): Promise<void> | null {
    const n = Math.floor(at / PIECE[step]),
      key = `${step}:${n}`,
      have = this.pieces.get(key);
    if (have !== undefined) return have instanceof Promise ? have : null;
    const q = new URLSearchParams({ market: this.market!, step: String(step), from: String(n * PIECE[step]), to: String((n + 1) * PIECE[step]) });
    const job = get<{ step: number; recorded: boolean; bars: Row[] }>("/api/replays/history?" + q).then(
      (a) => {
        const d = a.data;
        const good = !errorOf(a) && d?.step === step && Array.isArray(d.bars) && d.bars.every((b) => Array.isArray(b) && b.length === 6 && b.every(Number.isFinite));
        this.pieces.set(key, good && (d.recorded || step === 60) ? d.bars : null);
      },
      () => void this.pieces.set(key, null),
    );
    this.pieces.set(key, job);
    return job;
  }
  private needed(s: Span, ms: number): [Step, number][] {
    if (!this.market || ms <= s.start || ms >= s.closeAt) return [];
    const [from, to] = this.traded(s),
      sec = Math.floor(ms / 1000),
      out: [Step, number][] = [];
    if (!this.minutely) for (let t = from; t < Math.min(sec, to); t = (Math.floor(t / PIECE[60]) + 1) * PIECE[60]) out.push([60, t]);
    if (sec < to && sec % 60) out.push([1, sec]);
    return out;
  }
  /** Fetches what candle `s` needs at `ms`; null when nothing is on its way. */
  load(s: Span, ms: number): Promise<void> | null {
    const jobs = this.needed(s, ms).flatMap(([step, at]) => this.ask(step, at) ?? []);
    return jobs.length ? Promise.all(jobs).then(() => {}) : null;
  }

  /** The recorded rows of `[from, to)`; null when some of it was never recorded. */
  private rows(step: Step, from: number, to: number): Row[] | null {
    const out: Row[] = [];
    for (let t = from; t < to; t = (Math.floor(t / PIECE[step]) + 1) * PIECE[step]) {
      const p = this.piece(step, t);
      if (!Array.isArray(p)) return null;
      for (const row of p) if (row[0] >= from && row[0] < to) out.push(row);
    }
    return out;
  }

  /** Whether the prices of candle `s` at `ms` are a guess, and inside what: "" when they are recorded. */
  guess(s: Span, ms: number): "" | "minute" | "candle" {
    const base = s.bar.baseline ? Date.parse(s.bar.baseline.at) : s.at[0];
    if (base !== undefined && (ms >= base || !s.bar.baseline)) return "";
    if (this.market) {
      const [from, to] = this.traded(s),
        sec = Math.floor(ms / 1000);
      if (this.needed(s, ms).some(([step, at]) => this.piece(step, at) instanceof Promise)) return "";
      const at = Math.max(from, Math.min(sec, to - 1)),
        seconds = this.piece(1, at);
      if (Array.isArray(seconds)) return "";
      if (this.minutely || Array.isArray(this.piece(60, at))) return seconds === undefined && sec % 60 === 0 ? "" : "minute";
    }
    return this.minutely ? "minute" : "candle";
  }

  /** The candle `bar`, which traded from `from` to `to`, as it stood at `ms`. Null when nothing had, or it is still loading. */
  candle = (s: Span, bar: ReplayBar, to: number, ms: number): ReplayBar | null => {
    if (this.market) {
      if (this.needed(s, ms).some(([step, at]) => !this.settled(step, at))) return null;
      const got = this.recorded(s, ms);
      if (got) return joined(bar, got);
    }
    return this.guessed(bar, s.start, to, ms);
  };
  private settled(step: Step, at: number) {
    const p = this.piece(step, at);
    return p !== undefined && !(p instanceof Promise);
  }

  private recorded(s: Span, ms: number): PathBar[] | null {
    const [from, to] = this.traded(s),
      sec = Math.min(Math.floor(ms / 1000), to),
      minute = sec - (sec % 60);
    const tail = sec > minute ? this.rows(1, minute, sec) : [];
    if (this.minutely) return tail && tail.map(toBar);
    const key = `${from}:${minute}`;
    if (this.sum?.key !== key) {
      const rows = this.rows(60, from, minute);
      if (!rows) return null;
      const all = joined(s.bar, rows.map(toBar));
      this.sum = { key, bar: all ? [{ ...all, time: from }] : [] };
    }
    if (tail) return [...this.sum.bar, ...tail.map(toBar)];
    const row = this.rows(60, minute, minute + 60);
    if (!row) return null;
    if (row.length && this.minute?.row !== row[0]) this.minute = { row: row[0], rows: guessSeconds(this.steps, toBar(row[0])) };
    return [...this.sum.bar, ...(row.length ? this.minute!.rows.slice(0, sec - minute) : [])];
  }

  private guessed(bar: ReplayBar, from: number, to: number, ms: number): ReplayBar | null {
    if (this.path?.bar.time !== bar.time || this.path.from !== from || this.path.to !== to) {
      const n = Math.max(1, Math.min(MOST_STEPS, Math.round((to - from) / 1000)));
      this.path = { bar, from, to, each: (to - from) / n, rows: guessSeconds(this.steps, { ...bar, time: Math.floor(from / 1000) }, n) };
    }
    return joined(bar, this.path.rows.slice(0, Math.floor((ms - from) / this.path.each)));
  }
}
