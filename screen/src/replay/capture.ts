import { post, errorOf } from "../api";
import { aggregate, barStartFrom, isIntra, lastTrade, nyParts, nyWall, regularTrade, type DaySize, type Session, type Size, type PBar, type IBar } from "../chartdata";
import { h, clear } from "../ui";
import { barEndMs, chartBars, nyWallToUtcMs, type ReplayBar, type ReplayTick } from "./engine";

export interface ClockAnchorInfo {
  seq: number;
  epoch?: number;
  sleepEpoch?: number;
  serverJumpEpoch?: number;
  recvOrder?: number;
  posDrift?: number;
  hadPosGap?: boolean;
  serverExact?: boolean;
  serverDrift?: number;
  serverShiftSeq?: number;
  serverMinMs: number;
  serverMaxMs: number;
  monoMs: number;
  deviceMs: number;
  sentMono: number;
  sentDevice: number;
}

export interface ProvisionalQuoteSnapshot {
  q: any;
  recvMono: number;
  recvDevice: number;
  recvPosDrift?: number;
  recvEpoch?: number;
  recvSleepEpoch?: number;
  recvOrder?: number;
  applyBars: boolean;
  barWatermark?: number;
}

const CAPTURE_JUMP_MS = 250;
const TIGHT_RTT_MS = 250;
const sameAwake = (m1: number, d1: number, m2: number, d2: number) => Math.abs((d2 - d1) - (m2 - m1)) <= CAPTURE_JUMP_MS;
const continuousEpoch = (e1: number | undefined, e2: number | undefined) => e1 === undefined || e2 === undefined || e1 === e2;
const withinPosDrift = (d1: number | undefined, d2: number | undefined) =>
  d1 === undefined || d2 === undefined || Math.abs(d2 - d1) <= CAPTURE_JUMP_MS;
const withinTotalDrift = (
  p1: number | undefined,
  s1: number | undefined,
  p2: number | undefined,
  s2: number | undefined,
): boolean =>
  withinPosDrift(p1, p2) &&
  (p1 === undefined || p2 === undefined || Math.abs((p2 + (s2 ?? 0)) - (p1 + (s1 ?? 0))) <= CAPTURE_JUMP_MS);
function posDriftBetween(
  m1: number,
  d1: number,
  drift1: number | undefined,
  m2: number,
  d2: number,
  drift2: number | undefined,
): number {
  const netGap = (d2 - d1) - (m2 - m1);
  const trackedGap = drift1 !== undefined && drift2 !== undefined ? drift2 - drift1 : 0;
  return Math.min(CAPTURE_JUMP_MS, Math.max(0, netGap, trackedGap));
}

interface View {
  symbol: string;
  size: Size;
  source: string;
  ext: boolean;
  shown: (PBar | IBar)[];
  session?: Session;
  sessionHours?: string;
  lastQuoteAt?: number;
  nowMs?: () => number;
  monoMs?: () => number;
  deviceMs?: () => number;
  syncClock?: () => Promise<boolean | void>;
  clockDisagrees?: () => boolean;
  clockBehindPossible?: () => boolean;
  clockMaxPositiveGap?: () => number;
  nowAtMono?: (monoAt: number) => number;
  clockAnchor?: () => ClockAnchorInfo | null;
  clockEpochs?: () => { discontinuity: number; sleep: number; serverJump?: number; posDrift?: number; serverDrift?: number; serverShiftSeq?: number; serverExtraUpper?: number; order?: number };
  provisionalQuotes?: () => ProvisionalQuoteSnapshot[];
  dailyBars?: () => PBar[];
}

export function quoteTrade(q: any, size: Size, ext: boolean, sessionHours?: string, session?: Session) {
  const sessMode = sessionHours ?? (ext ? "extended" : "regular");
  const useExt = isIntra(size) && sessMode !== "regular";
  if (!useExt) return regularTrade(q, session);
  const trade = lastTrade(q) ?? regularTrade(q, session);
  if (!trade || !Number.isFinite(trade.at)) return null;
  if (sessMode === "extended") {
    const hm = nyParts(new Date(trade.at)).hm;
    if (hm < "04:00" || hm >= "20:00") return null;
  }
  return trade;
}

function nextBarStartMs(tradeAtMs: number, size: Size, anchorStartMs: number): number {
  if (isIntra(size)) return nyWallToUtcMs(barStartFrom(nyWall(tradeAtMs), size, nyWall(anchorStartMs)));
  const { date, dow } = nyParts(new Date(tradeAtMs));
  const [y, m, d] = date.split("-").map(Number);
  if (size === "1D") return nyWallToUtcMs(Date.UTC(y, m - 1, d, 0, 0, 0) / 1000);
  if (size === "1W") {
    const offsetMon = dow === 0 ? -6 : 1 - dow;
    return nyWallToUtcMs(Date.UTC(y, m - 1, d + offsetMon, 0, 0, 0) / 1000);
  }
  return nyWallToUtcMs(Date.UTC(y, m - 1, 1, 0, 0, 0) / 1000);
}

/** `keep` gets the buttons, `row` what they say. `recorded` hears a recording start and end, and with the end when it is saved. */
export function captureControls(keep: HTMLElement, current: () => View, row = keep, recorded: (on: boolean, saved?: Promise<void>) => void = () => {}) {
  const saved = h("span", { class: "replay-toast", role: "status" });
  const saveButton = h(
    "button",
    {
      type: "button",
      class: "mini",
      title: "Save setup snapshot",
      onclick: () => {
        if (enabled) void saveSetup(snapshot());
      },
    },
    "Save",
  ) as HTMLButtonElement;
  const record = h("button", { type: "button", class: "mini", title: "Record live ticks", onclick: toggleRecording }, "Record") as HTMLButtonElement;
  keep.append(saveButton, record);
  row.append(saved);

  let enabled = true;
  let recording: ReturnType<typeof snapshot> | null = null;
  function setEnabled(on: boolean) {
    enabled = on;
    saveButton.disabled = !enabled || inFlight > 0;
    record.disabled = !enabled && !recording;
  }

  function snapshot() {
    const { symbol, size, source, ext, shown, session, sessionHours, lastQuoteAt } = current();
    const bars: ReplayBar[] = chartBars(shown);
    const rawDaily = !isIntra(size) ? current().dailyBars?.() : undefined;
    return {
      symbol,
      bar_size: size,
      source,
      ext,
      session,
      sessionHours,
      initialBars: bars.length,
      initialQuoteAt: lastQuoteAt,
      recStartedAt: 0,
      recStartedMono: 0,
      recStartedDevice: 0,
      recStartedPosDrift: undefined as number | undefined,
      recAnchorSeq: 0,
      recEpoch: undefined as number | undefined,
      recSleepEpoch: undefined as number | undefined,
      recServerJumpEpoch: undefined as number | undefined,
      recServerDrift: undefined as number | undefined,
      recServerShiftSeq: undefined as number | undefined,
      recServerUpperShift: 0,
      recOrder: undefined as number | undefined,
      recStartedUncertain: false,
      recStartBounds: null as { min: number; max: number } | null,
      recReversible: false,
      recAwaitNewerAnchor: false,
      recStartSealed: false,
      provisionalQuotes: (current().provisionalQuotes?.() ?? []).map((p) => ({ ...p })),
      provisionalApplied: false,
      clockSync: null as Promise<void> | null,
      origBars: bars.map((b) => ({ ...b })),
      origDaily: rawDaily ? rawDaily.map((b) => ({ ...b })) : undefined,
      pendingQuotes: [] as Array<{
        q: any;
        qSource?: string;
        recvMono: number;
        recvDevice: number;
        recvEpoch?: number;
        recvSleepEpoch?: number;
        recvPosDrift?: number;
        recvOrder?: number;
        anchor: ClockAnchorInfo | null;
      }>,
      bars,
      ticks: [] as ReplayTick[],
    };
  }
  let recordTimer: ReturnType<typeof setTimeout> | undefined;
  let inFlight = 0;
  let activeSeq = 0;

  const readNowMs = () => Math.trunc(current().nowMs?.() ?? Date.now());
  const readMonoMs = () => current().monoMs?.() ?? (typeof performance !== "undefined" && typeof performance.now === "function" ? performance.now() : 0);
  const readDeviceMs = () => current().deviceMs?.() ?? Date.now();
  const liveNowMs = (data: ReturnType<typeof snapshot>) => {
    const wallNow = readNowMs();
    const monoElapsed = Math.max(0, Math.round(readMonoMs() - data.recStartedMono));
    const floorNow = (data.recStartBounds ? data.recStartBounds.min : data.recStartedAt) + monoElapsed;
    return Math.max(floorNow, wallNow);
  };
  function applyBaselineForTime(bars: ReplayBar[], barSize: Size, atMs: number) {
    const last = bars[bars.length - 1];
    if (!last) return;
    const lastStart = Date.parse(last.time);
    if (atMs >= lastStart && atMs < barEndMs(lastStart, barSize)) {
      last.baseline = {
        at: new Date(atMs).toISOString(),
        open: last.open,
        high: last.high,
        low: last.low,
        close: last.close,
        volume: last.volume,
      };
    } else {
      delete last.baseline;
    }
  }

  function appendTickToBars(data: ReturnType<typeof snapshot>, tradeAtMs: number, price: number) {
    const { bars, ticks } = data;
    const last = bars[bars.length - 1];
    const start = Date.parse(last.time);
    const barEnd = barEndMs(start, data.bar_size);
    const at = new Date(tradeAtMs).toISOString();
    if (tradeAtMs >= barEnd) {
      const time = new Date(nextBarStartMs(tradeAtMs, data.bar_size, start)).toISOString();
      bars.push({ time, open: price, high: price, low: price, close: price, volume: 0 });
      if (bars.length > 5000) bars.shift();
    } else {
      last.high = Math.max(last.high, price);
      last.low = Math.min(last.low, price);
      last.close = price;
    }
    ticks.push({ at, price });
  }

  function applyValidatedTrade(data: ReturnType<typeof snapshot>, tradeAt: number, price: number, maxAt: number) {
    if (!Number.isFinite(tradeAt) || !Number.isFinite(price) || price <= 0) return;
    if (tradeAt <= data.recStartedAt || tradeAt > maxAt) return;
    if (data.initialQuoteAt !== undefined && tradeAt <= data.initialQuoteAt) return;
    const { bars, ticks } = data;
    const last = bars[bars.length - 1];
    const start = Date.parse(last.time);
    const barEnd = barEndMs(start, data.bar_size);
    if (last.baseline) {
      if (tradeAt <= Date.parse(last.baseline.at)) return;
    } else if (bars.length === data.initialBars && !ticks.length && data.recStartedAt >= barEnd) {
      if (tradeAt < barEnd) return;
    } else if (tradeAt < start) {
      return;
    }
    const prevTick = ticks.at(-1);
    const prevAt = prevTick ? Date.parse(prevTick.at) : -Infinity;
    if (tradeAt < prevAt || (tradeAt === prevAt && price === prevTick?.price)) return;
    appendTickToBars(data, tradeAt, price);
  }

  function applyValidatedQuote(data: ReturnType<typeof snapshot>, view: View, q: any, curNow: number) {
    const trade = quoteTrade(q, data.bar_size, data.ext, data.sessionHours, data.session ?? view.session);
    if (!trade) return;
    applyValidatedTrade(data, trade.at, trade.px, curNow);
  }

  function dayBucketKey(date: string, size: DaySize): string {
    if (size === "1M") return date.slice(0, 7);
    if (size === "1W") {
      const d = new Date(`${date}T00:00:00Z`);
      const offsetMon = (d.getUTCDay() + 6) % 7;
      d.setUTCDate(d.getUTCDate() - offsetMon);
      return d.toISOString().slice(0, 10);
    }
    return date;
  }

  function patchDailyWithQuote(
    dailyBars: PBar[],
    q: any,
    trade: { at: number; px: number },
    session?: Session,
  ): boolean {
    const last = dailyBars[dailyBars.length - 1];
    const today = session?.day;
    if (!last || !today || nyParts(new Date(trade.at)).date !== today) return false;
    const px = trade.px;
    const hi = typeof q?.high === "number" && Number.isFinite(q.high) && q.high > 0 ? q.high : null;
    const lo = typeof q?.low === "number" && Number.isFinite(q.low) && q.low > 0 ? q.low : null;
    const ranged = hi !== null && lo !== null && lo <= px && px <= hi;
    if (last.time === today) {
      last.close = px;
      last.high = Math.max(last.high, px, ranged ? hi! : px);
      last.low = Math.min(last.low, px, ranged ? lo! : px);
      last.q = true;
      return true;
    }
    if (last.time < today) {
      const open = typeof q?.open === "number" && Number.isFinite(q.open) && q.open > 0 ? q.open : null;
      const o = open !== null && (!ranged || (lo! <= open && open <= hi!)) ? open : px;
      dailyBars.push({
        time: today,
        open: o,
        high: Math.max(ranged ? hi! : px, px, o),
        low: Math.min(ranged ? lo! : px, px, o),
        close: px,
        q: true,
        ...(typeof q?.volume === "number" ? { volume: q.volume } : {}),
      });
      return true;
    }
    return false;
  }

  function patchReplayBarsWithQuote(
    bars: ReplayBar[],
    barSize: Size,
    q: any,
    trade: { at: number; px: number },
    session?: Session,
  ): boolean {
    if (!bars.length) return false;
    const px = trade.px;
    if (isIntra(barSize)) {
      for (let i = bars.length - 1; i >= 0; i--) {
        const start = Date.parse(bars[i].time);
        const end = barEndMs(start, barSize);
        if (trade.at >= start && trade.at < end) {
          bars[i].high = Math.max(bars[i].high, px);
          bars[i].low = Math.min(bars[i].low, px);
          bars[i].close = px;
          return true;
        }
        if (trade.at >= end) {
          const time = new Date(nextBarStartMs(trade.at, barSize, start)).toISOString();
          const bar: ReplayBar = { time, open: px, high: px, low: px, close: px, volume: 0 };
          if (i === bars.length - 1) {
            bars.push(bar);
            if (bars.length > 5000) bars.shift();
          } else {
            bars.splice(i + 1, 0, bar);
          }
          return true;
        }
      }
      return false;
    }
    const last = bars[bars.length - 1];
    const today = session?.day;
    if (!today || nyParts(new Date(trade.at)).date !== today) return false;
    const hi = typeof q?.high === "number" && Number.isFinite(q.high) && q.high > 0 ? q.high : null;
    const lo = typeof q?.low === "number" && Number.isFinite(q.low) && q.low > 0 ? q.low : null;
    const ranged = hi !== null && lo !== null && lo <= px && px <= hi;
    const lastDate = nyParts(new Date(Date.parse(last.time))).date;
    const lastBucket = dayBucketKey(lastDate, barSize as DaySize);
    const todayBucket = dayBucketKey(today, barSize as DaySize);
    if (lastBucket === todayBucket) {
      last.close = px;
      last.high = Math.max(last.high, px, ranged ? hi! : px);
      last.low = Math.min(last.low, px, ranged ? lo! : px);
      return true;
    }
    if (lastBucket < todayBucket) {
      const open = typeof q?.open === "number" && Number.isFinite(q.open) && q.open > 0 ? q.open : null;
      const o = open !== null && (!ranged || (lo! <= open && open <= hi!)) ? open : px;
      const time = new Date(nyWallToUtcMs(Date.parse(`${today}T00:00:00Z`) / 1000)).toISOString();
      bars.push({
        time,
        open: o,
        high: Math.max(ranged ? hi! : px, px, o),
        low: Math.min(ranged ? lo! : px, px, o),
        close: px,
        volume: typeof q?.volume === "number" ? q.volume : 0,
      });
      if (bars.length > 5000) bars.shift();
      return true;
    }
    return false;
  }

  function applyFrozenProvisionalQuotes(
    data: ReturnType<typeof snapshot>,
    view: View,
    anchor: ClockAnchorInfo | null,
    live: boolean,
  ): void {
    if (!anchor || data.provisionalApplied || data.provisionalQuotes.length === 0) return;
    data.provisionalApplied = true;
    let patched = false;
    const sess = data.session ?? view.session;
    for (const item of data.provisionalQuotes) {
      if (
        !continuousEpoch(item.recvEpoch, anchor.epoch) ||
        !continuousEpoch(item.recvSleepEpoch, anchor.sleepEpoch) ||
        !withinPosDrift(item.recvPosDrift, anchor.posDrift) ||
        item.recvMono > anchor.monoMs ||
        (item.recvMono === anchor.monoMs &&
          item.recvOrder !== undefined &&
          anchor.recvOrder !== undefined &&
          item.recvOrder > anchor.recvOrder) ||
        !sameAwake(item.recvMono, item.recvDevice, anchor.monoMs, anchor.deviceMs)
      ) {
        continue;
      }
      const gap = posDriftBetween(
        item.recvMono,
        item.recvDevice,
        item.recvPosDrift,
        anchor.monoMs,
        anchor.deviceMs,
        anchor.posDrift,
      );
      const arrMin = Math.trunc(anchor.serverMinMs + (item.recvMono - anchor.monoMs) - gap);
      const trade = quoteTrade(item.q, data.bar_size, data.ext, data.sessionHours, sess);
      if (!trade || !Number.isFinite(trade.at) || !Number.isFinite(trade.px) || trade.px <= 0 || trade.at > arrMin) {
        continue;
      }
      if (data.initialQuoteAt !== undefined && trade.at < data.initialQuoteAt) continue;
      data.initialQuoteAt = Math.max(data.initialQuoteAt ?? -Infinity, trade.at);
      if (item.applyBars && (item.barWatermark === undefined || trade.at > item.barWatermark)) {
        if (!isIntra(data.bar_size) && data.origDaily && data.origDaily.length > 0) {
          if (patchDailyWithQuote(data.origDaily, item.q, trade, sess)) patched = true;
        } else if (patchReplayBarsWithQuote(data.origBars, data.bar_size, item.q, trade, sess)) {
          patched = true;
        }
      }
    }
    if (patched) {
      if (!isIntra(data.bar_size) && data.origDaily && data.origDaily.length > 0) {
        data.origBars = chartBars(aggregate(data.origDaily, data.bar_size as DaySize));
      }
      data.initialBars = data.origBars.length;
      if (!live) data.bars = data.origBars.map((b) => ({ ...b }));
    }
  }

  function syncServerDriftToStartBounds(data: ReturnType<typeof snapshot>, view: View): void {
    if (!data.recStartBounds || data.recServerDrift === undefined || data.recStartSealed) return;
    const curEpochs = view.clockEpochs?.();
    const driftGrew = curEpochs?.serverDrift !== undefined && curEpochs.serverDrift > data.recServerDrift;
    const seqGrew =
      data.recServerShiftSeq !== undefined &&
      curEpochs?.serverShiftSeq !== undefined &&
      curEpochs.serverShiftSeq > data.recServerShiftSeq;
    if (!driftGrew && !seqGrew) return;
    const driftDelta = Math.max(0, (curEpochs?.serverDrift ?? 0) - data.recServerDrift);
    const totalShift = driftDelta + Math.max(0, Math.round(curEpochs?.serverExtraUpper ?? 0));
    const add = totalShift - data.recServerUpperShift;
    if (add <= 0) return;
    data.recServerUpperShift = totalShift;
    data.recStartBounds = { min: data.recStartBounds.min, max: data.recStartBounds.max + add };
    data.recStartedAt = data.recStartBounds.max;
    data.recReversible = true;
    data.recAwaitNewerAnchor = true;
    const kept = data.ticks.filter((tk) => Date.parse(tk.at) > data.recStartedAt);
    data.bars = data.origBars.map((b) => ({ ...b }));
    data.ticks = [];
    applyBaselineForTime(data.bars, data.bar_size, data.recStartedAt);
    for (const tk of kept) appendTickToBars(data, Date.parse(tk.at), tk.price);
  }

  function maybeSealStart(data: ReturnType<typeof snapshot>, anchor: ClockAnchorInfo | null) {
    if (
      anchor &&
      data.recStartBounds &&
      !data.recStartedUncertain &&
      !data.recReversible &&
      !data.recAwaitNewerAnchor &&
      !anchor.hadPosGap &&
      anchor.sentMono >= data.recStartedMono &&
      anchor.monoMs >= data.recStartedMono &&
      anchor.serverDrift === data.recServerDrift &&
      anchor.serverShiftSeq === data.recServerShiftSeq
    ) {
      data.recStartSealed = true;
    }
  }

  function updateStartBounds(data: ReturnType<typeof snapshot>, anchor: ClockAnchorInfo | null) {
    if (!anchor || anchor.seq <= data.recAnchorSeq) return;
    if (
      !continuousEpoch(data.recEpoch, anchor.epoch) ||
      !continuousEpoch(data.recSleepEpoch, anchor.sleepEpoch) ||
      !continuousEpoch(data.recServerJumpEpoch, anchor.serverJumpEpoch) ||
      !withinTotalDrift(data.recStartedPosDrift, data.recServerDrift, anchor.posDrift, anchor.serverDrift) ||
      !sameAwake(data.recStartedMono, data.recStartedDevice, anchor.sentMono, anchor.sentDevice) ||
      !sameAwake(data.recStartedMono, data.recStartedDevice, anchor.monoMs, anchor.deviceMs)
    ) {
      return;
    }
    const d = data.recStartedMono - anchor.monoMs;
    const knownOrder = anchor.recvOrder !== undefined && data.recOrder !== undefined;
    const clickAfterAnchor = d > 0 || (d === 0 && knownOrder && anchor.recvOrder! < data.recOrder!);
    const anchorAfterClick = d < 0 || (d === 0 && knownOrder && anchor.recvOrder! > data.recOrder!);
    const fwdGap = posDriftBetween(
      anchor.monoMs,
      anchor.deviceMs,
      anchor.posDrift,
      data.recStartedMono,
      data.recStartedDevice,
      data.recStartedPosDrift,
    );
    const backGap = posDriftBetween(
      data.recStartedMono,
      data.recStartedDevice,
      data.recStartedPosDrift,
      anchor.monoMs,
      anchor.deviceMs,
      anchor.posDrift,
    );
    const pMin = clickAfterAnchor ? Math.trunc(anchor.serverMinMs + d) : Math.trunc(anchor.serverMinMs + d - backGap);
    const pMax = anchorAfterClick ? Math.trunc(anchor.serverMaxMs + d) : Math.trunc(anchor.serverMaxMs + d + fwdGap);
    if ((!anchor.hadPosGap && pMax === pMin) || (anchorAfterClick && !anchor.hadPosGap)) {
      data.recAwaitNewerAnchor = false;
    }
    if (data.recStartedUncertain) {
      data.recStartBounds = { min: pMin, max: pMax };
      data.recStartedAt = pMax;
      data.recStartedUncertain = false;
      data.recReversible = true;
      return;
    }
    if (data.recStartBounds) {
      const curWidth = data.recStartBounds.max - data.recStartBounds.min;
      const pWidth = pMax - pMin;
      const interMin = Math.max(data.recStartBounds.min, pMin);
      const interMax = Math.min(data.recStartBounds.max, pMax);
      if (interMin <= interMax) {
        if (interMin > data.recStartBounds.min || interMax < data.recStartBounds.max) {
          data.recStartBounds = { min: interMin, max: interMax };
          if (data.recReversible || data.ticks.length === 0) {
            data.recStartedAt = interMax;
            if (data.ticks.length === 0) {
              data.bars = data.origBars.map((b) => ({ ...b }));
              applyBaselineForTime(data.bars, data.bar_size, data.recStartedAt);
            }
          }
        }
      } else if ((data.recReversible || data.ticks.length === 0) && interMin - interMax <= 50 && pWidth <= TIGHT_RTT_MS && pWidth < curWidth) {
        const nextMin = Math.max(data.recStartBounds.min, pMin);
        const nextMax = Math.max(nextMin, pMax);
        data.recStartBounds = { min: nextMin, max: nextMax };
        data.recStartedAt = nextMax;
        if (data.ticks.length === 0) {
          data.bars = data.origBars.map((b) => ({ ...b }));
          applyBaselineForTime(data.bars, data.bar_size, data.recStartedAt);
        }
      }
    }
    if (
      anchorAfterClick &&
      anchor.sentMono >= data.recStartedMono &&
      !anchor.hadPosGap &&
      !data.recStartedUncertain &&
      data.recStartBounds &&
      anchor.serverDrift === data.recServerDrift &&
      anchor.serverShiftSeq === data.recServerShiftSeq &&
      !data.recReversible &&
      !data.recAwaitNewerAnchor
    ) {
      data.recStartSealed = true;
    }
  }

  function arrivalBoundsFor(
    item: { recvMono: number; recvDevice: number; recvEpoch?: number; recvSleepEpoch?: number; recvPosDrift?: number; recvOrder?: number; anchor: ClockAnchorInfo | null },
    data: ReturnType<typeof snapshot>,
    latestAnchor: ClockAnchorInfo | null,
  ): { min: number; max: number } | null {
    let min = -Infinity;
    let max = Infinity;
    let hasAny = false;
    const merge = (cMin: number, cMax: number) => {
      if (!hasAny) {
        min = cMin;
        max = cMax;
        hasAny = true;
        return;
      }
      const iMin = Math.max(min, cMin);
      const iMax = Math.min(max, cMax);
      if (iMin <= iMax) {
        min = iMin;
        max = iMax;
      }
    };
    const boundsFromAnchor = (anchor: ClockAnchorInfo): [number, number] | null => {
      if (
        !continuousEpoch(anchor.epoch, item.recvEpoch) ||
        !continuousEpoch(anchor.sleepEpoch, item.recvSleepEpoch) ||
        !withinPosDrift(anchor.posDrift, item.recvPosDrift) ||
        !sameAwake(anchor.monoMs, anchor.deviceMs, item.recvMono, item.recvDevice)
      ) {
        return null;
      }
      const d = item.recvMono - anchor.monoMs;
      const knownOrder = item.recvOrder !== undefined && anchor.recvOrder !== undefined;
      const itemAfter = d > 0 || (d === 0 && knownOrder && item.recvOrder! > anchor.recvOrder!);
      const anchorAfter = d < 0 || (d === 0 && knownOrder && item.recvOrder! < anchor.recvOrder!);
      const gapBack = posDriftBetween(
        item.recvMono,
        item.recvDevice,
        item.recvPosDrift,
        anchor.monoMs,
        anchor.deviceMs,
        anchor.posDrift,
      );
      const gapFwd = posDriftBetween(
        anchor.monoMs,
        anchor.deviceMs,
        anchor.posDrift,
        item.recvMono,
        item.recvDevice,
        item.recvPosDrift,
      );
      const lo = itemAfter ? Math.trunc(anchor.serverMinMs + d) : Math.trunc(anchor.serverMinMs + d - gapBack);
      const hi = anchorAfter ? Math.trunc(anchor.serverMaxMs + d) : Math.trunc(anchor.serverMaxMs + d + gapFwd);
      return [lo, hi];
    };
    if (
      data.recStartBounds &&
      continuousEpoch(data.recEpoch, item.recvEpoch) &&
      continuousEpoch(data.recSleepEpoch, item.recvSleepEpoch) &&
      withinPosDrift(data.recStartedPosDrift, item.recvPosDrift) &&
      (item.recvMono > data.recStartedMono ||
        (item.recvMono === data.recStartedMono &&
          (item.recvOrder === undefined || data.recOrder === undefined || item.recvOrder >= data.recOrder))) &&
      sameAwake(data.recStartedMono, data.recStartedDevice, item.recvMono, item.recvDevice)
    ) {
      const d = Math.round(item.recvMono - data.recStartedMono);
      const gap = posDriftBetween(
        data.recStartedMono,
        data.recStartedDevice,
        data.recStartedPosDrift,
        item.recvMono,
        item.recvDevice,
        item.recvPosDrift,
      );
      merge(data.recStartBounds.min + d, data.recStartBounds.max + d + gap);
    }
    if (item.anchor) {
      const b = boundsFromAnchor(item.anchor);
      if (b) merge(b[0], b[1]);
    }
    if (latestAnchor) {
      const b = boundsFromAnchor(latestAnchor);
      if (b) merge(b[0], b[1]);
    }
    return hasAny ? { min, max } : null;
  }

  function hasAmbiguousPending(data: ReturnType<typeof snapshot>, view: View): boolean {
    if (data.recStartedUncertain || !data.recStartBounds) return true;
    if (data.recStartBounds.max - data.recStartBounds.min > 2_000) return true;
    const latestAnchor = view.clockAnchor?.() ?? null;
    for (const item of data.pendingQuotes) {
      const trade = quoteTrade(item.q, data.bar_size, data.ext, data.sessionHours, data.session ?? view.session);
      if (!trade || !Number.isFinite(trade.at) || !Number.isFinite(trade.px) || trade.px <= 0) continue;
      if (data.initialQuoteAt !== undefined && trade.at <= data.initialQuoteAt) continue;
      if (
        data.recStartBounds.max - data.recStartBounds.min > TIGHT_RTT_MS &&
        trade.at > data.recStartBounds.min &&
        trade.at <= data.recStartBounds.max
      ) {
        return true;
      }
      const arr = arrivalBoundsFor(item, data, latestAnchor);
      if (!arr) return true;
      if (arr.max - arr.min > TIGHT_RTT_MS && trade.at > arr.min && trade.at <= arr.max) return true;
    }
    return false;
  }

  function reconcileStart(data: ReturnType<typeof snapshot>, view: View, final = false, stopCap?: number): boolean {
    syncServerDriftToStartBounds(data, view);
    if (!data.recStartedUncertain && !data.recReversible && data.pendingQuotes.length === 0) {
      updateStartBounds(data, view.clockAnchor?.() ?? null);
      return true;
    }
    if (view.clockAnchor === undefined) {
      if (!view.nowAtMono || view.clockDisagrees?.()) return false;
      const syncedStart = Math.trunc(view.nowAtMono(data.recStartedMono));
      data.recStartedAt = syncedStart;
      data.recStartedUncertain = false;
      data.recReversible = false;
      const prevTicks = data.ticks.slice();
      data.bars = data.origBars.map((b) => ({ ...b }));
      data.ticks = [];
      applyBaselineForTime(data.bars, data.bar_size, syncedStart);
      for (const tk of prevTicks) {
        applyValidatedTrade(data, Date.parse(tk.at), tk.price, stopCap ?? Infinity);
        if (data.ticks.length >= 20_000) break;
      }
      const queued = data.pendingQuotes.splice(0);
      for (const item of queued) {
        if (data.ticks.length >= 20_000) break;
        const arrivalNow = Math.max(
          data.recStartedAt + Math.max(0, Math.round(item.recvMono - data.recStartedMono)),
          Math.trunc(view.nowAtMono(item.recvMono)),
        );
        const cappedNow = stopCap !== undefined ? Math.min(arrivalNow, stopCap) : arrivalNow;
        applyValidatedQuote(data, view, item.q, cappedNow);
        if (data.ticks.length >= 20_000) break;
      }
      return true;
    }
    const latestAnchor = view.clockAnchor();
    applyFrozenProvisionalQuotes(data, view, latestAnchor, true);
    updateStartBounds(data, latestAnchor);
    if (data.recStartedUncertain || !data.recStartBounds) return false;
    const boundsWide = data.recStartBounds.max - data.recStartBounds.min > TIGHT_RTT_MS;
    if (!final && (boundsWide || data.recAwaitNewerAnchor)) return false;
    if (hasAmbiguousPending(data, view)) return false;
    const queued = data.pendingQuotes.slice();
    for (const item of queued) {
      if (!arrivalBoundsFor(item, data, latestAnchor)) return false;
    }
    const prevTicks = data.ticks.slice();
    data.bars = data.origBars.map((b) => ({ ...b }));
    data.ticks = [];
    applyBaselineForTime(data.bars, data.bar_size, data.recStartedAt);
    for (const tk of prevTicks) {
      applyValidatedTrade(data, Date.parse(tk.at), tk.price, stopCap ?? Infinity);
      if (data.ticks.length >= 20_000) break;
    }
    data.pendingQuotes.length = 0;
    for (const item of queued) {
      if (data.ticks.length >= 20_000) break;
      const arr = arrivalBoundsFor(item, data, latestAnchor)!;
      const arrivalCap = stopCap !== undefined ? Math.min(arr.min, stopCap) : arr.min;
      applyValidatedQuote(data, view, item.q, arrivalCap);
      if (data.ticks.length >= 20_000) break;
    }
    data.recReversible = false;
    maybeSealStart(data, latestAnchor);
    return true;
  }

  function onSymbolChange() {
    activeSeq++;
    clear(saved);
  }

  async function saveSetup(
    data: ReturnType<typeof snapshot>,
    live = false,
    stopAt = readNowMs(),
    stopMono?: number,
    stopDevice?: number,
    stopEpochs?: { discontinuity: number; sleep: number; serverJump?: number; posDrift?: number; serverDrift?: number; serverShiftSeq?: number; serverExtraUpper?: number; order?: number },
  ) {
    if (!live && (!enabled || inFlight > 0)) return;
    if (!data.bars.length) {
      if (saved.isConnected) clear(saved, "No bars to save");
      return;
    }
    const snapMono = stopMono ?? readMonoMs();
    const snapDevice = stopDevice ?? readDeviceMs();
    const initView = current();
    const snapEpochs = stopEpochs ?? initView.clockEpochs?.();
    const snapDiscontinuityEpoch = snapEpochs?.discontinuity;
    const snapSleepEpoch = snapEpochs?.sleep;
    const snapServerJumpEpoch = snapEpochs?.serverJump;
    const snapPosDrift = snapEpochs?.posDrift;
    const snapServerDrift = snapEpochs?.serverDrift;
    const snapOrder = snapEpochs?.order;
    const hasAnchorApi = typeof initView.clockAnchor === "function";
    const stopAnchorBefore = hasAnchorApi ? initView.clockAnchor!() : null;
    const missingAnchorBefore = hasAnchorApi && !stopAnchorBefore;
    const stopAnchorCoversSleep = Boolean(
      live &&
        stopAnchorBefore &&
        stopAnchorBefore.seq > data.recAnchorSeq &&
        (stopAnchorBefore.monoMs > data.recStartedMono ||
          (stopAnchorBefore.monoMs === data.recStartedMono &&
            (stopAnchorBefore.recvOrder === undefined ||
              data.recOrder === undefined ||
              stopAnchorBefore.recvOrder >= data.recOrder))) &&
        stopAnchorBefore.sentMono >= data.recStartedMono &&
        snapMono >= stopAnchorBefore.monoMs &&
        (snapDevice - stopAnchorBefore.deviceMs) - (snapMono - stopAnchorBefore.monoMs) <= CAPTURE_JUMP_MS &&
        continuousEpoch(stopAnchorBefore.sleepEpoch, snapSleepEpoch) &&
        continuousEpoch(stopAnchorBefore.serverJumpEpoch, snapServerJumpEpoch) &&
        continuousEpoch(data.recServerJumpEpoch, stopAnchorBefore.serverJumpEpoch) &&
        continuousEpoch(data.recServerJumpEpoch, snapServerJumpEpoch) &&
        withinTotalDrift(stopAnchorBefore.posDrift, stopAnchorBefore.serverDrift, snapPosDrift, snapServerDrift) &&
        !initView.clockBehindPossible?.(),
    );
    const recToStopBehind =
      live &&
      !stopAnchorCoversSleep &&
      (snapMono < data.recStartedMono ||
        (snapDevice - data.recStartedDevice) - (snapMono - data.recStartedMono) > CAPTURE_JUMP_MS ||
        !continuousEpoch(data.recSleepEpoch, snapSleepEpoch) ||
        !continuousEpoch(data.recServerJumpEpoch, snapServerJumpEpoch) ||
        !withinTotalDrift(data.recStartedPosDrift, data.recServerDrift, snapPosDrift, snapServerDrift));
    const stopWasBehind =
      missingAnchorBefore ||
      (stopAnchorBefore
        ? snapMono < stopAnchorBefore.monoMs ||
          (snapDevice - stopAnchorBefore.deviceMs) - (snapMono - stopAnchorBefore.monoMs) > CAPTURE_JUMP_MS ||
          !continuousEpoch(stopAnchorBefore.sleepEpoch, snapSleepEpoch) ||
          !continuousEpoch(stopAnchorBefore.serverJumpEpoch, snapServerJumpEpoch) ||
          !withinTotalDrift(stopAnchorBefore.posDrift, stopAnchorBefore.serverDrift, snapPosDrift, snapServerDrift)
        : Boolean(initView.clockBehindPossible?.())) ||
      recToStopBehind ||
      Boolean(initView.clockBehindPossible?.());
    const isStopBehind = (v: View): boolean => {
      const hasApi = typeof v.clockAnchor === "function";
      const a = v.clockAnchor?.();
      if (!a) return hasApi || Boolean(v.clockBehindPossible?.());
      const curEpochs = v.clockEpochs?.();
      if (v.monoMs && v.monoMs() < a.monoMs) return true;
      if (stopWasBehind) {
        return (
          a.seq <= (stopAnchorBefore?.seq ?? 0) ||
          (snapMono === a.monoMs && a.recvOrder !== undefined && snapOrder !== undefined && a.recvOrder < snapOrder) ||
          !sameAwake(snapMono, snapDevice, a.sentMono, a.sentDevice) ||
          !sameAwake(snapMono, snapDevice, a.monoMs, a.deviceMs) ||
          !continuousEpoch(snapDiscontinuityEpoch, a.epoch) ||
          !continuousEpoch(snapSleepEpoch, a.sleepEpoch) ||
          !continuousEpoch(a.sleepEpoch, curEpochs?.sleep) ||
          !continuousEpoch(snapServerJumpEpoch, a.serverJumpEpoch) ||
          !continuousEpoch(a.serverJumpEpoch, curEpochs?.serverJump) ||
          !withinTotalDrift(snapPosDrift, snapServerDrift, a.posDrift, a.serverDrift) ||
          !withinTotalDrift(a.posDrift, a.serverDrift, curEpochs?.posDrift, curEpochs?.serverDrift)
        );
      }
      return (
        (snapDevice - a.deviceMs) - (snapMono - a.monoMs) > CAPTURE_JUMP_MS ||
        !continuousEpoch(a.sleepEpoch, snapSleepEpoch) ||
        !continuousEpoch(a.sleepEpoch, curEpochs?.sleep) ||
        !continuousEpoch(a.serverJumpEpoch, snapServerJumpEpoch) ||
        !continuousEpoch(a.serverJumpEpoch, curEpochs?.serverJump) ||
        !withinTotalDrift(a.posDrift, a.serverDrift, snapPosDrift, snapServerDrift) ||
        !withinTotalDrift(a.posDrift, a.serverDrift, curEpochs?.posDrift, curEpochs?.serverDrift) ||
        Boolean(v.clockBehindPossible?.())
      );
    };
    inFlight++;
    if (saveButton.isConnected) saveButton.disabled = true;
    const seq = ++activeSeq;
    try {
      if (data.clockSync) await data.clockSync;
      const view = current();
      if (live) syncServerDriftToStartBounds(data, view);
      if (live && (data.recStartedUncertain || data.recReversible)) reconcileStart(data, view, false);
      const needsTighten = live && (data.recReversible || data.pendingQuotes.length > 0) && hasAmbiguousPending(data, view);
      if ((data.recStartedUncertain || needsTighten || isStopBehind(view) || view.clockDisagrees?.()) && view.syncClock) {
        await view.syncClock();
      }
      const afterView = current();
      const finalAnchor = afterView.clockAnchor?.() ?? null;
      if (finalAnchor) applyFrozenProvisionalQuotes(data, afterView, finalAnchor, live);
      if (live) syncServerDriftToStartBounds(data, afterView);
      if (live && finalAnchor) updateStartBounds(data, finalAnchor);
      let curNow = stopAt;
      const recFloorElapsedNow = live
        ? (data.recStartBounds ? data.recStartBounds.min : data.recStartedAt) + Math.max(0, Math.round(snapMono - data.recStartedMono))
        : stopAt;
      const finalAnchorSameAwake = Boolean(
        finalAnchor &&
          continuousEpoch(finalAnchor.epoch, snapDiscontinuityEpoch) &&
          continuousEpoch(finalAnchor.sleepEpoch, snapSleepEpoch) &&
          continuousEpoch(finalAnchor.serverJumpEpoch, snapServerJumpEpoch) &&
          withinTotalDrift(finalAnchor.posDrift, finalAnchor.serverDrift, snapPosDrift, snapServerDrift) &&
          sameAwake(finalAnchor.monoMs, finalAnchor.deviceMs, snapMono, snapDevice),
      );
      const finalAnchorCoversSnap = Boolean(
        finalAnchor &&
          (snapMono > finalAnchor.monoMs ||
            (snapMono === finalAnchor.monoMs &&
              (finalAnchor.recvOrder === undefined || snapOrder === undefined || finalAnchor.recvOrder <= snapOrder))) &&
          (snapDevice - finalAnchor.deviceMs) - (snapMono - finalAnchor.monoMs) <= CAPTURE_JUMP_MS &&
          continuousEpoch(finalAnchor.sleepEpoch, snapSleepEpoch) &&
          continuousEpoch(finalAnchor.serverJumpEpoch, snapServerJumpEpoch) &&
          withinTotalDrift(finalAnchor.posDrift, finalAnchor.serverDrift, snapPosDrift, snapServerDrift) &&
          !afterView.clockBehindPossible?.(),
      );
      if (finalAnchor && (finalAnchorSameAwake || finalAnchorCoversSnap)) {
        const anchorAfterClick =
          finalAnchor.seq > (stopAnchorBefore?.seq ?? 0) &&
          (snapMono < finalAnchor.monoMs ||
            (snapMono === finalAnchor.monoMs &&
              (finalAnchor.recvOrder === undefined || snapOrder === undefined || finalAnchor.recvOrder >= snapOrder)));
        const clickToAnchorGap = anchorAfterClick
          ? posDriftBetween(
              snapMono,
              snapDevice,
              snapPosDrift,
              finalAnchor.monoMs,
              finalAnchor.deviceMs,
              finalAnchor.posDrift,
            )
          : 0;
        const syncedStop = Math.trunc(finalAnchor.serverMinMs + (snapMono - finalAnchor.monoMs) - clickToAnchorGap);
        curNow = live ? Math.max(recFloorElapsedNow, syncedStop) : syncedStop;
      } else if (
        live &&
        data.recStartBounds &&
        continuousEpoch(data.recSleepEpoch, snapSleepEpoch) &&
        continuousEpoch(data.recServerJumpEpoch, snapServerJumpEpoch) &&
        withinTotalDrift(data.recStartedPosDrift, data.recServerDrift, snapPosDrift, snapServerDrift) &&
        sameAwake(data.recStartedMono, data.recStartedDevice, snapMono, snapDevice)
      ) {
        curNow = recFloorElapsedNow;
      } else if (!hasAnchorApi && afterView.nowAtMono && !afterView.clockDisagrees?.()) {
        const syncedStop = Math.trunc(afterView.nowAtMono(snapMono));
        curNow = live ? Math.max(recFloorElapsedNow, syncedStop) : syncedStop;
      }
      if (live) {
        const ok = reconcileStart(data, afterView, true, curNow);
        const serverJumpedLive =
          !continuousEpoch(data.recServerJumpEpoch, snapServerJumpEpoch) ||
          !continuousEpoch(data.recServerJumpEpoch, finalAnchor?.serverJumpEpoch) ||
          !continuousEpoch(data.recServerJumpEpoch, afterView.clockEpochs?.().serverJump);
        if (
          !ok ||
          data.recStartedUncertain ||
          serverJumpedLive ||
          isStopBehind(afterView) ||
          (data.recStartBounds && curNow < data.recStartBounds.min)
        ) {
          if (saved.isConnected && seq === activeSeq) clear(saved, "Clock out of sync; unable to verify recording timestamps");
          return;
        }
        if (data.ticks.some((tk) => Date.parse(tk.at) > curNow)) {
          const validTicks = data.ticks.filter((tk) => Date.parse(tk.at) <= curNow);
          data.bars = data.origBars.map((b) => ({ ...b }));
          data.ticks = [];
          applyBaselineForTime(data.bars, data.bar_size, data.recStartedAt);
          for (const tk of validTicks) appendTickToBars(data, Date.parse(tk.at), tk.price);
        }
        if (data.ticks.length === 0 && data.recStartBounds && curNow < data.recStartedAt) {
          data.recStartedAt = curNow;
          data.recStartBounds = { min: data.recStartBounds.min, max: curNow };
          data.bars = data.origBars.map((b) => ({ ...b }));
          applyBaselineForTime(data.bars, data.bar_size, data.recStartedAt);
        }
      }
      const {
        ext: _ext,
        session: _sess,
        sessionHours: _sh,
        initialBars: _ib,
        initialQuoteAt: _iq,
        recStartedAt: _rs,
        recStartedMono: _rm,
        recStartedDevice: _rd,
        recStartedPosDrift: _rpd,
        recAnchorSeq: _ras,
        recEpoch: _re,
        recSleepEpoch: _rse,
        recServerJumpEpoch: _rsje,
        recServerDrift: _rsd,
        recServerShiftSeq: _rsss,
        recServerUpperShift: _rsus,
        recOrder: _ro,
        recStartedUncertain: _ru,
        recStartBounds: _rsb,
        recReversible: _rr,
        recAwaitNewerAnchor: _rana,
        recStartSealed: _rssl,
        provisionalQuotes: _prq,
        provisionalApplied: _pra,
        clockSync: _cs,
        origBars: _ob,
        origDaily: _od,
        pendingQuotes: _pq,
        ...payload
      } = data;
      const { bars, ticks } = data;
      const last = bars[bars.length - 1];
      const lastMs = Date.parse(last.time);
      const lastBarEnd = barEndMs(lastMs, data.bar_size);
      const missingAnchorAfter = typeof afterView.clockAnchor === "function" && !finalAnchor;
      const preSleepStopLower =
        stopAnchorBefore && snapMono >= stopAnchorBefore.monoMs
          ? Math.trunc(stopAnchorBefore.serverMinMs + (snapMono - stopAnchorBefore.monoMs))
          : !hasAnchorApi && !stopWasBehind
            ? stopAt
            : -Infinity;
      if (!live && (missingAnchorAfter || (isStopBehind(afterView) && preSleepStopLower < lastBarEnd))) {
        if (saved.isConnected && seq === activeSeq) clear(saved, "Clock out of sync; unable to verify recording timestamps");
        return;
      }
      const end = Math.max(
        lastMs,
        Date.parse(last.baseline?.at ?? bars[0].time),
        Date.parse(ticks.at(-1)?.at ?? bars[0].time),
        data.recStartedAt,
        live ? curNow : Math.min(curNow, lastBarEnd),
      );
      if (saved.isConnected && seq === activeSeq) clear(saved, `Saving ${data.symbol} ${data.bar_size}…`);
      const r = await post("/api/replays", {
        ...payload,
        capture_mode: live ? "live" : "snapshot",
        started_at: bars[0].time,
        ended_at: new Date(end).toISOString(),
      });
      if (seq !== activeSeq || !saved.isConnected) return;
      const err = errorOf(r);
      if (err) return clear(saved, err);
      const warn = Array.isArray(r.data?.warnings) && r.data.warnings.length ? ` (${r.data.warnings.join("; ")})` : "";
      clear(saved, `Saved ${data.symbol} ${data.bar_size} replay #${r.data.id}${warn} — `, h("a", { "data-nav": "1", href: `/replay?id=${r.data.id}` }, "Open"));
    } finally {
      inFlight = Math.max(0, inFlight - 1);
      if (saveButton.isConnected) saveButton.disabled = !enabled || inFlight > 0;
    }
  }

  function stopRecording() {
    if (!recording) return;
    const data = recording;
    const stopMono = readMonoMs();
    const stopDevice = readDeviceMs();
    const stopAt = liveNowMs(data);
    const stopEpochs = current().clockEpochs?.();
    clearTimeout(recordTimer);
    if (record.isConnected) {
      record.textContent = "Record";
      record.classList.remove("recording");
    }
    recording = null;
    if (record.isConnected) record.disabled = !enabled;
    recorded(false, saveSetup(data, true, stopAt, stopMono, stopDevice, stopEpochs));
  }

  function toggleRecording() {
    if (recording) return stopRecording();
    if (!enabled) return;
    const view = current();
    if (!view.shown.length) return clear(saved, "No bars to record");
    const snap = snapshot();
    const recMono = readMonoMs();
    const recDev = readDeviceMs();
    const nowMs = readNowMs();
    const hasAnchorApi = typeof view.clockAnchor === "function";
    const anchor = hasAnchorApi ? view.clockAnchor!() : null;
    const recEpochs = view.clockEpochs?.();
    const missingAnchor = hasAnchorApi && !anchor;
    const uncertain = missingAnchor || Boolean(view.clockBehindPossible?.() ?? view.clockDisagrees?.());
    snap.recStartedAt = nowMs;
    snap.recStartedMono = recMono;
    snap.recStartedDevice = recDev;
    snap.recStartedPosDrift = recEpochs?.posDrift;
    snap.recAnchorSeq = anchor?.seq ?? 0;
    snap.recEpoch = recEpochs?.discontinuity;
    snap.recSleepEpoch = recEpochs?.sleep;
    snap.recServerJumpEpoch = recEpochs?.serverJump;
    snap.recServerDrift = recEpochs?.serverDrift;
    snap.recServerShiftSeq = recEpochs?.serverShiftSeq;
    snap.recServerUpperShift = 0;
    snap.recOrder = recEpochs?.order;
    snap.recStartedUncertain = uncertain;
    if (!uncertain && anchor) {
      const pMin = Math.trunc(anchor.serverMinMs + (recMono - anchor.monoMs));
      const basePosGap = Math.min(
        CAPTURE_JUMP_MS,
        Math.max(0, Math.round(view.clockMaxPositiveGap?.() ?? Math.max(0, (recDev - anchor.deviceMs) - (recMono - anchor.monoMs)))),
      );
      const serverExtra =
        (recEpochs?.serverDrift !== undefined &&
          anchor.serverDrift !== undefined &&
          recEpochs.serverDrift > anchor.serverDrift) ||
        (recEpochs?.serverShiftSeq !== undefined &&
          anchor.serverShiftSeq !== undefined &&
          recEpochs.serverShiftSeq > anchor.serverShiftSeq)
          ? Math.max(0, Math.round(recEpochs.serverExtraUpper ?? 0))
          : 0;
      const posGap = basePosGap + serverExtra;
      const pMax = Math.trunc(anchor.serverMaxMs + (recMono - anchor.monoMs)) + posGap;
      snap.recStartBounds = { min: pMin, max: pMax };
      snap.recStartedAt = pMax;
      snap.recReversible = pMax - pMin > TIGHT_RTT_MS || posGap > 0 || Boolean(anchor.hadPosGap);
      snap.recAwaitNewerAnchor = posGap > 0 || Boolean(anchor.hadPosGap);
    } else if (uncertain) {
      snap.recReversible = true;
    }
    applyBaselineForTime(snap.bars, snap.bar_size, snap.recStartedAt);
    if (uncertain && view.syncClock) {
      snap.clockSync = view.syncClock().then(() => {
        const v = current();
        if (reconcileStart(snap, v, false) && snap === recording && snap.ticks.length >= 20_000) stopRecording();
      });
    }
    activeSeq++;
    recording = snap;
    clear(saved);
    record.textContent = "Stop recording";
    record.classList.add("recording");
    recorded(true);
    recordTimer = setTimeout(stopRecording, 60 * 60_000);
  }

  function recordQuote(q: any, qSource?: string) {
    const data = recording;
    if (!data) return;
    const view = current();
    if (
      view.symbol !== data.symbol ||
      view.size !== data.bar_size ||
      view.source !== data.source ||
      view.ext !== data.ext ||
      view.sessionHours !== data.sessionHours
    ) {
      stopRecording();
      return;
    }
    if (qSource && qSource !== data.source) return;
    if (q?.symbol && q.symbol !== data.symbol) return;
    syncServerDriftToStartBounds(data, view);
    if (data.recStartedUncertain || data.recReversible) {
      if (!reconcileStart(data, view, false)) {
        const t = quoteTrade(q, data.bar_size, data.ext, data.sessionHours, data.session ?? view.session);
        if (t && Number.isFinite(t.at)) {
          if (data.initialQuoteAt !== undefined && t.at <= data.initialQuoteAt) return;
          if (!data.recStartedUncertain && data.recStartBounds && t.at <= data.recStartBounds.min) return;
        }
        if (data.pendingQuotes.length < 20_000) {
          const curEpochs = view.clockEpochs?.();
          data.pendingQuotes.push({
            q,
            qSource,
            recvMono: readMonoMs(),
            recvDevice: readDeviceMs(),
            recvEpoch: curEpochs?.discontinuity,
            recvSleepEpoch: curEpochs?.sleep,
            recvPosDrift: curEpochs?.posDrift,
            recvOrder: curEpochs?.order,
            anchor: view.clockAnchor?.() ?? null,
          });
        }
        return;
      }
      if (data.ticks.length >= 20_000) {
        stopRecording();
        return;
      }
    } else if (data.recStartBounds) {
      updateStartBounds(data, view.clockAnchor?.() ?? null);
    }
    applyValidatedQuote(data, view, q, liveNowMs(data));
    if (data.ticks.length >= 20_000) stopRecording();
  }

  return { stopRecording, recordQuote, setEnabled, onSymbolChange, toggleRecording, said: saved };
}
