import { askYes } from "../asknow";
import {
  CandlestickSeries,
  ColorType,
  createChart,
  createSeriesMarkers,
  HistogramSeries,
  LineSeries,
  type IPriceLine,
  type UTCTimestamp,
} from "lightweight-charts";
import { get, post, errorOf } from "../api";
import { nyWall, type IBar } from "../chartdata";
import { DrawingLayer } from "../drawings/layer";
import { nyTime } from "../fmt";
import { LEAVE } from "../orderreq";
import { forward, speedsFor, speedWords, usualSpeed } from "../replay/clock";
import {
  barEndMs,
  buildTimeline,
  candleAt,
  chartBars,
  intervalMs,
  moments,
  opensAt,
  priceDigits,
  runningLines,
  spanAt,
  spans,
  stateAt,
  visibleDrawings,
  type ReplayBar,
  type ReplayDetail,
  type ReplayFrameState,
  type ReplayNote,
  type ReplaySummary,
} from "../replay/engine";
import { historyPanel } from "../replay/history";
import { Inside } from "../replay/inside";
import { isReplayInitialSafe } from "../replay/shell";
import { fromTop } from "../scanner/fromtop";
import { clear, h } from "../ui";

const button = (label: string, onclick: () => void) => h("button", { class: "mini", type: "button", onclick }, label);
const field = (label: string, value = "") => h("input", { placeholder: label, "aria-label": label, value }) as HTMLInputElement;
const pick = (label: string, items: string[], selected = "") =>
  h(
    "select",
    { "aria-label": label },
    ...items.map((value) => h("option", { value, selected: value === selected }, value || label)),
  ) as HTMLSelectElement;
const row = (...nodes: (Node | string)[]) => h("div", { class: "row rp-row" }, ...nodes);
const grades = ["", "A", "B", "C", "D"];
const clock = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  month: "short",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
  second: "2-digit",
});
const ny = (ms: number) => clock.format(ms) + " NY";
const fmt = (v: number | null, digits = 2) => (v === null ? "—" : v.toFixed(digits));
/** While it plays, the last candle is drawn again this often (ms). */
const FRAME = 100;
/** From this speed on the clock goes in whole minutes, so no seconds are fetched that nobody could see. */
const BY_MINUTES = 600;
const metaQueues = new Map<number, Promise<unknown>>();
function enqueueMeta<T>(id: number, fn: () => Promise<T>): Promise<T> {
  const prev = metaQueues.get(id) ?? Promise.resolve();
  const run = prev.catch(() => {}).then(fn);
  const tail = run.then(
    () => {},
    () => {},
  );
  metaQueues.set(id, tail);
  void tail.finally(() => {
    if (metaQueues.get(id) === tail) metaQueues.delete(id);
  });
  return run;
}

function isValidDetail(d: unknown, expectedId: number): d is ReplayDetail {
  if (!d || typeof d !== "object") return false;
  const x = d as Record<string, unknown>;
  if (
    x.id !== expectedId ||
    typeof x.symbol !== "string" ||
    typeof x.title !== "string" ||
    typeof x.bar_size !== "string" ||
    typeof x.source !== "string" ||
    typeof x.grade !== "string" ||
    !Array.isArray(x.tags) ||
    (x.capture_mode !== "snapshot" && x.capture_mode !== "live") ||
    typeof x.started_at !== "string" ||
    !Number.isFinite(Date.parse(x.started_at)) ||
    typeof x.ended_at !== "string" ||
    !Number.isFinite(Date.parse(x.ended_at)) ||
    typeof x.stream_safe !== "boolean" ||
    !Array.isArray(x.bars) ||
    x.bars.length === 0 ||
    !Array.isArray(x.ticks) ||
    !Array.isArray(x.executions) ||
    !Array.isArray(x.notes) ||
    !Array.isArray(x.drawings) ||
    !Array.isArray(x.news)
  )
    return false;
  return x.bars.every(
    (b) =>
      b &&
      typeof b === "object" &&
      typeof (b as any).time === "string" &&
      Number.isFinite(Date.parse((b as any).time)) &&
      Number.isFinite((b as any).open) &&
      Number.isFinite((b as any).high) &&
      Number.isFinite((b as any).low) &&
      Number.isFinite((b as any).close) &&
      Number.isFinite((b as any).volume),
  );
}

export function replayPage(el: HTMLElement) {
  const q = new URLSearchParams(location.search);
  const lockedSafe = q.get("safe") === "1";
  let safeState = lockedSafe || isReplayInitialSafe("/replay", location.search);
  const symbol = field("Symbol", q.get("symbol") ?? "");
  const grade = pick("Grade", grades);
  const sidebarSafe = h("input", { type: "checkbox", checked: safeState, disabled: lockedSafe }) as HTMLInputElement;
  const list = h("div", { class: "rp-list" });
  const work = h("section", { class: "panel rp-work" }, "Select a saved setup");
  const message = h("div", { role: "status" });
  const capture = h("div");
  const past = historyPanel(q, async (ask) => {
    const mine = ++saveSeq;
    const r = await post<{ id: number }>("/api/replays/history", { ...ask, stream_safe: safeState });
    const id = r.data?.id;
    const err = errorOf(r) ?? (r.unreadable || !Number.isSafeInteger(id) ? "Invalid save replay response" : null);
    if (!root.isConnected) return null;
    if (!err) void refresh();
    if (err || mine !== saveSeq) return err;
    await load(id, safeState);
    return null;
  });
  const root = h(
    "div",
    { class: "rp" },
    past.el,
    capture,
    message,
    h(
      "div",
      { class: "rp-grid" },
      h(
        "aside",
        { class: "panel" },
        h("h2", {}, "Saved Setups"),
        row(symbol, grade, button("Filter", refresh), h("label", {}, sidebarSafe, "Stream-Safe")),
        list,
      ),
      work,
    ),
  );
  clear(el, root);
  let dispose = () => {};
  let syncPlayerSafe: ((on: boolean) => void) | null = null;
  let loadSeq = 0,
    activeGen = 0,
    saveSeq = 0,
    listing = 0,
    privacySeq = 0,
    userSafeOverride: boolean | null = null;
  const emitStreamSafe = (on: boolean) => window.dispatchEvent(new CustomEvent("station:stream-safe", { detail: on }));
  function applySafe(next: boolean, syncPlayer = false) {
    safeState = lockedSafe || next;
    sidebarSafe.checked = safeState;
    emitStreamSafe(safeState);
    if (syncPlayer) syncPlayerSafe?.(safeState);
  }
  sidebarSafe.addEventListener("change", () => {
    privacySeq++;
    const next = lockedSafe || sidebarSafe.checked;
    userSafeOverride = next ? true : null;
    applySafe(next, true);
  });
  window.addEventListener(
    LEAVE,
    () => {
      loadSeq++;
      activeGen++;
      saveSeq++;
      listing++;
      privacySeq++;
      userSafeOverride = null;
      syncPlayerSafe = null;
      emitStreamSafe(false);
      dispose();
    },
    { once: true },
  );
  function failed(r: Awaited<ReturnType<typeof get>>, expectedId?: number) {
    const err =
      errorOf(r) ??
      (r.unreadable
        ? "Unreadable server response"
        : expectedId !== undefined && !isValidDetail(r.data, expectedId)
          ? "Invalid replay payload"
          : null);
    clear(message, err ? h("span", { class: "bad" }, err) : "");
    return !!err;
  }
  async function refresh() {
    const mine = ++listing;
    const params = new URLSearchParams({ symbol: symbol.value.trim(), grade: grade.value });
    const r = await get<{ replays: ReplaySummary[] }>("/api/replays?" + params);
    if (mine !== listing || failed(r)) return;
    if (!Array.isArray(r.data?.replays)) {
      clear(message, h("span", { class: "bad" }, "Invalid replay list"));
      return;
    }
    clear(
      list,
      ...r.data.replays.map((s) => {
        const open = button("", () => load(s.id, s.stream_safe));
        open.append(
          row(
            h("strong", {}, s.symbol),
            h("span", { class: s.capture_mode === "live" ? "bad" : "dim" }, s.capture_mode === "live" ? "LIVE" : "SNAP"),
            s.grade,
          ),
          h("div", {}, s.title || nyTime(s.started_at)),
          h("small", { class: "dim" }, `${s.execution_count} executions · ${s.brokers.join(" ")} · ${s.note_count} notes`),
        );
        return open;
      }),
    );
    if (!list.childElementCount) clear(list, "No saved setups");
  }
  grade.onchange = refresh;
  symbol.onchange = refresh;
  async function load(id: number, expectSafe?: boolean) {
    const seq = ++loadSeq;
    const startPrivacy = privacySeq;
    saveSeq++;
    if (expectSafe !== false || userSafeOverride === true) applySafe(true, true);
    const r = await get<ReplayDetail>("/api/replays/" + id);
    if (seq !== loadSeq) return;
    if (failed(r, id)) {
      applySafe(true, true);
      return;
    }
    const nextSafe = lockedSafe || (privacySeq !== startPrivacy ? safeState : userSafeOverride === true ? true : r.data.stream_safe);
    const gen = ++activeGen;
    dispose();
    clear(capture);
    if (nextSafe) applySafe(true, false);
    try {
      const playerHandle = player(
        work,
        { ...r.data, stream_safe: nextSafe },
        async (path, body) => {
          if (gen !== activeGen) return;
          const reply = await post(`/api/replays/${id}${path}`, body);
          if (gen !== activeGen || failed(reply)) return;
          if (path === "/delete") {
            loadSeq++;
            activeGen++;
            syncPlayerSafe = null;
            dispose();
            dispose = () => {};
            clear(work, "Select a saved setup");
            applySafe(true, false);
          }
          void refresh();
          return reply.data;
        },
        lockedSafe,
        (on) => {
          privacySeq++;
          userSafeOverride = on ? true : null;
          applySafe(on, false);
        },
      );
      syncPlayerSafe = playerHandle.setSafe;
      dispose = () => {
        syncPlayerSafe = null;
        playerHandle.dispose();
      };
      applySafe(nextSafe, false);
    } catch (err) {
      syncPlayerSafe = null;
      dispose = () => {};
      applySafe(true, false);
      clear(work, "Unable to render replay.");
      clear(message, h("span", { class: "bad" }, err instanceof Error ? err.message : "Failed to render replay"));
    }
  }
  const sym = q.get("symbol"),
    boundsErr = q.get("bounds_error") === "1",
    hasTradeIntent = boundsErr || q.has("trade_id") || q.has("from") || q.has("to"),
    from = Date.parse(q.get("from") ?? ""),
    to = Date.parse(q.get("to") ?? "");
  if (sym && hasTradeIntent && !boundsErr && Number.isFinite(from) && Number.isFinite(to) && to >= from) {
    const feed = pick("Source", ["Schwab", "Webull", "Moomoo", "IBKR"]);
    const savedBySource = new Map<string, number>();
    const syncReopen = () => {
      reopen.hidden = !savedBySource.has(feed.value.toLowerCase());
    };
    const reopen = button("Reopen Saved Replay", () => {
      const id = savedBySource.get(feed.value.toLowerCase());
      if (id !== undefined) void load(id, safeState);
    });
    reopen.hidden = true;
    feed.addEventListener("change", syncReopen);
    const save = button("Save Setup Replay", async () => {
      const mine = ++saveSeq;
      const source = feed.value.toLowerCase();
      const existing = savedBySource.get(source);
      if (existing !== undefined) {
        await load(existing, safeState);
        return;
      }
      save.setAttribute("disabled", "");
      try {
        const span = source === "webull" || source === "moomoo" ? "1 D" : "5 D";
        const params = new URLSearchParams({ symbol: sym, size: "1m", span, source, ext: "1" });
        const barsReply = await get<{ bars: IBar[]; problem?: string }>("/api/market/bars?" + params);
        if (mine !== saveSeq || failed(barsReply)) return;
        const bars = chartBars((barsReply.data?.bars ?? []).filter((b) => typeof b.utc === "number" && Number.isFinite(b.utc) && b.utc * 1000 >= from - 900000 && b.utc * 1000 <= to + 900000));
        const covers = (ms: number) =>
          bars.some((b) => {
            const s = Date.parse(b.time);
            return s <= ms && ms < s + 60000;
          });
        if (!bars.length || Date.parse(bars[0].time) > from || Date.parse(bars[bars.length - 1].time) + 60000 <= to || !covers(from) || !covers(to))
          return clear(message, h("span", { class: "warn" }, barsReply.data?.problem || "Minute bars unavailable for this trade"));
        const result = await post<{ id: number; warnings?: string[] }>("/api/replays", {
          symbol: sym,
          trade_id: Number(q.get("trade_id")) || null,
          bars,
          capture_mode: "snapshot",
          bar_size: "1m",
          source,
          stream_safe: safeState,
          started_at: bars[0].time,
          ended_at: new Date(Date.parse(bars[bars.length - 1].time) + 60000).toISOString(),
        });
        const createdId =
          !errorOf(result) && !result.unreadable && typeof result.data?.id === "number" && Number.isFinite(result.data.id)
            ? result.data.id
            : null;
        if (createdId !== null && capture.isConnected) {
          savedBySource.set(source, createdId);
          syncReopen();
        }
        if (mine !== saveSeq || failed(result)) return;
        if (createdId === null) {
          clear(message, h("span", { class: "bad" }, "Invalid save replay response"));
          return;
        }
        if (Array.isArray(result.data?.warnings) && result.data.warnings.length) clear(message, h("span", { class: "warn" }, result.data.warnings.join(" · ")));
        void refresh();
        await load(createdId, safeState);
      } finally {
        save.removeAttribute("disabled");
      }
    });
    capture.append(row(sym, ny(from), "–", ny(to), feed, save, reopen));
  } else if (sym && hasTradeIntent) {
    const errText = `Trade Log bounds for ${sym} are unavailable or invalid and cannot be replayed automatically.`;
    clear(message, h("span", { class: "bad" }, errText));
    capture.append(row(sym, h("span", { class: "bad", role: "alert" }, errText)));
  }
  void refresh().then(past.load);
  const initialId = Number(q.get("id"));
  if (Number.isFinite(initialId) && initialId > 0) void load(initialId);
  else applySafe(safeState, false);
}

function player(
  host: HTMLElement,
  r: ReplayDetail,
  write: (path: string, body?: unknown) => Promise<any>,
  lockedSafe: boolean,
  onSafeChange: (on: boolean) => void,
) {
  const rawStart = Date.parse(r.started_at);
  const rawEnd = Date.parse(r.ended_at);
  const end = Number.isFinite(rawEnd) ? rawEnd : Date.parse(r.bars.at(-1)?.time ?? "") || Date.now();
  const stops = buildTimeline(r.bars, r.ticks, r.bar_size, end);
  const startBound = Number.isFinite(rawStart) ? Math.min(rawStart, stops[0]) : stops[0];
  const endBound = Math.max(end, stops[stops.length - 1]);
  const warnings = [...(r.warnings ?? [])];
  if (r.executions_truncated && !warnings.some((w) => /truncat/i.test(w))) {
    warnings.push("Executions were truncated at 2,000 rows; position and P&L below are incomplete.");
  }
  const incomplete = warnings.length > 0;
  const digits = priceDigits(r);
  const warningBanner = warnings.length
    ? h("div", { class: "bad", role: "alert" }, warnings.join(" · "))
    : "";
  const title = field("Title", r.title),
    grade = pick("Grade", grades, r.grade),
    tags = field("Tags", r.tags.join(", "));
  const guessed = h("div", { class: "rp-guess", hidden: true, title: "The open, high, low, close and volume are real. The way between them is a likely path, not the recorded one." });
  const box = h("div", { class: "rp-chart" }, guessed);
  const info = h("div", { class: "rp-info" }),
    time = h("strong");
  const checks = row();
  function check(label: string, checked: boolean, parent = checks) {
    const c = h("input", { type: "checkbox", checked, onchange: render }) as HTMLInputElement;
    parent.append(h("label", {}, c, label));
    return c;
  }
  const safe = check("Stream-Safe", lockedSafe || r.stream_safe);
  safe.disabled = lockedSafe;
  const isSafe = () => lockedSafe || safe.checked;
  const volume = check("Volume", true),
    vwap = check("VWAP", true),
    ema9 = check("EMA9", false),
    ema20 = check("EMA20", false);
  const barSecs = intervalMs(r.bar_size) / 1000;
  const speed = h(
    "select",
    { "aria-label": "Speed", title: "How fast time runs" },
    ...speedsFor(barSecs).map((x) => h("option", { value: String(x), selected: x === usualSpeed(barSecs) }, speedWords(x))),
  ) as HTMLSelectElement;
  const play = button("Play", toggle);
  const slider = h("input", { type: "range", min: 0, max: stops.length - 1, value: 0, "aria-label": "Replay timeline" }) as HTMLInputElement;
  const marks = h("div", { class: "rp-marks" });
  const tabs = row(),
    editor = row(),
    content = h("div", { class: "rp-content" });
  const future = row(),
    reveal = check("Reveal future fills", false, future);
  let tab = "Notes",
    index = 0,
    timer: ReturnType<typeof setInterval> | undefined,
    metaRev = 0,
    disposed = false;
  const markMetaDirty = () => {
    metaRev++;
    save.textContent = "Save";
  };
  safe.addEventListener("change", () => {
    markMetaDirty();
    onSafeChange(isSafe());
  });
  const save = button("Save", () => {
    const rev = metaRev;
    const body = {
      title: title.value,
      grade: grade.value,
      tags: tags.value
        .split(",")
        .map((t) => t.trim())
        .filter(Boolean),
      stream_safe: isSafe(),
    };
    return enqueueMeta(r.id, async () => {
      if (disposed) return;
      if ((await write("", body)) && !disposed && rev === metaRev) save.textContent = "Saved";
    });
  });
  for (const control of [title, grade, tags]) {
    control.addEventListener("input", markMetaDirty);
    control.addEventListener("change", markMetaDirty);
  }
  clear(
    host,
    row(
      h("strong", {}, r.symbol),
      h("span", {}, r.bar_size),
      h("span", {}, r.source),
      title,
      grade,
      tags,
      save,
      button("Delete", async () => {
        if (await askYes("Delete this replay?")) {
          void enqueueMeta(r.id, async () => {
            if (disposed) return;
            await write("/delete");
          });
        }
      }),
    ),
    warningBanner,
    checks,
    box,
    row(
      play,
      button("Back 5", () => step(-5)),
      button("Step -1", () => step(-1)),
      button("+1", () => step(1)),
      speed,
      time,
    ),
    slider,
    marks,
    info,
    tabs,
    future,
    editor,
    content,
  );
  fromTop(host, box, "--rp-top");
  let chart: ReturnType<typeof createChart> | undefined;
  let series: any;
  let markers: any;
  let hist: any;
  let lines: { input: HTMLInputElement; line: any }[] = [];
  let layer: DrawingLayer | undefined;
  let keyAttached = false;
  const intra = /[mh]$/.test(r.bar_size);
  let wallByTime = new Map<string, UTCTimestamp>();
  let drawingTimeByTime = new Map<string, string>();
  const approxRanges: { firstTickAt: number; end: number; backfilled: boolean }[] = [];
  let levels: IPriceLine[] = [];
  let editingNote: ReplayNote | null = null;
  const list = spans(r),
    inside = new Inside(r),
    linesOf = runningLines(r),
    events = moments(r);
  /** The candles on the chart, and the state they were last drawn from in full. */
  let shown: ReplayBar[] = [],
    full: ReplayFrameState | undefined;
  /** A candle still open where a replay opens stays back until it is played or moved. */
  let held = false;
  const insideNow = () => (held ? undefined : inside.candle);
  function pause() {
    clearInterval(timer);
    timer = undefined;
    play.textContent = "Play";
    if (!disposed) drawGuessed();
  }
  function toggle() {
    if (timer !== undefined) return pause();
    if (index === stops.length - 1 && cursor >= stops[index]) opens === null ? seek(0) : seek(...spot(opens));
    held = false;
    play.textContent = "Pause";
    let was = performance.now(),
      due = 0,
      waiting = false;
    timer = setInterval(() => {
      const now = performance.now();
      const x = Number(speed.value),
        spent = Math.min(now - was, 1500);
      was = now;
      if (waiting) return;
      due += spent * x;
      const whole = (ms: number) => (x >= BY_MINUTES ? Math.floor(ms / 60_000) * 60_000 : Math.floor(ms));
      const aim = whole(cursor + due);
      if (aim <= cursor) return;
      const to = forward(list, cursor, aim - cursor, endBound);
      const job = fetchInside(to);
      if (job) {
        waiting = true;
        void job.finally(() => (waiting = false));
        return;
      }
      due = to === aim ? cursor + due - to : 0;
      void fetchInside(whole(to + 3000 * x));
      runTo(to);
      if (cursor >= endBound) pause();
    }, FRAME);
  }
  const fetchInside = (ms: number) => {
    const s = list[spanAt(list, ms)];
    return s ? inside.load(s, ms) : null;
  };
  let cursor = stops[0];
  function seek(i: number, exact?: number) {
    index = Math.max(0, Math.min(stops.length - 1, i));
    cursor = Math.floor(exact ?? stops[index]);
    held = false;
    const at = cursor,
      job = fetchInside(at);
    render();
    void job?.then(() => {
      if (!disposed && cursor === at && timer === undefined) render();
    });
  }
  /** Time runs on to `ms`: only the last candle is drawn again, unless something else comes into view. */
  function runTo(ms: number) {
    const before = cursor;
    cursor = ms;
    [index] = spot(ms);
    const came = (t: number) => t > before && t <= ms;
    if (!full || events.some(came) || r.notes.some((n) => came(n.at_ms))) return render(true);
    try {
      drawTail();
    } catch {
      render(true);
    }
  }
  function step(n: number) {
    pause();
    if (!n) return;
    if (n < 0 && index === 0 && cursor < stops[0]) return;
    if (n > 0 && cursor < stops[index]) return seek(index + n - 1);
    if (n < 0 && cursor > stops[index]) return seek(index + n + 1);
    seek(index + n);
  }
  function position(ms: number) {
    const i = stops.findIndex((t) => t >= ms);
    return i < 0 ? stops.length - 1 : i;
  }
  function spot(ms: number): [number, number] {
    const clamped = Math.max(startBound, Math.min(endBound, ms));
    const i = position(clamped);
    return [i > 0 && stops[i] > clamped ? i - 1 : i, clamped];
  }
  function jump(ms: number) {
    pause();
    seek(...spot(ms));
  }
  // Set before the first draw, so nothing after the start is ever shown.
  const opens = opensAt(r);
  if (opens !== null) {
    [index, cursor] = spot(opens);
    held = true;
  }
  slider.oninput = () => {
    pause();
    seek(Number(slider.value));
  };
  function key(e: KeyboardEvent) {
    if (e.altKey || e.metaKey || e.ctrlKey || (e.target as HTMLElement)?.closest?.("input,textarea,select,button,[contenteditable]")) return;
    if (e.key === " ") toggle();
    else if (e.key === "ArrowLeft" || e.key === "ArrowRight") step(e.key === "ArrowLeft" ? -1 : 1);
    else return;
    e.preventDefault();
  }
  function edit(n?: ReplayNote) {
    editingNote = n ?? null;
    const text = field("Note", n?.text),
      tag = pick("Tag", ["", "entry", "exit", "good", "mistake", "idea"], n?.tag);
    const kind = pick("Kind", ["note", "level"], n?.kind);
    kind.disabled = !!n;
    const price = field("Price", n?.price?.toString());
    price.type = "number";
    price.step = "any";
    clear(
      editor,
      text,
      tag,
      kind,
      price,
      button(n ? "Update" : "Add note", async () => {
        const at_ms = n?.at_ms ?? cursor;
        const bar = stateAt(r, at_ms, false, insideNow(), list).visibleBars.at(-1);
        const saved = await write(n ? "/notes/" + n.id : "/notes", {
          at_ms,
          bar_time: bar?.time,
          text: text.value,
          kind: kind.value,
          tag: tag.value,
          price: price.value ? Number(price.value) : bar?.close,
        });
        if (!saved) return;
        r.notes = [...r.notes.filter((item) => item.id !== saved.id), saved].sort((a, b) => a.at_ms - b.at_ms);
        edit();
        render();
      }),
    );
    if (n) editor.append(button("Discard", () => edit()));
  }
  for (const name of ["Notes", "Executions", "News"])
    tabs.append(
      button(name, () => {
        tab = name;
        render();
      }),
    );
  function mark(ms: number, label: string, color: string) {
    const m = button(label, () => jump(ms));
    m.style.left = (100 * position(ms)) / Math.max(1, stops.length - 1) + "%";
    m.style.color = color;
    m.title = ny(ms);
    marks.append(m);
  }
  const volumeOf = (b: ReplayBar) => ({ time: wallByTime.get(b.time)!, value: b.volume, color: b.close >= b.open ? "#287e70" : "#a34b55" });
  function drawFrame() {
    const visible = shown.map((b) => ({ ...b, time: drawingTimeByTime.get(b.time)! }));
    layer!.setFrame({
      series,
      bars: visible,
      daily: visible,
      readonly: true,
      aggregated: false,
      timeframe: intra ? "INTRA" : "1D",
      barSecs,
    });
  }
  function drawTime() {
    slider.value = String(index);
    time.textContent = ny(cursor);
    drawGuessed();
  }
  function drawGuessed() {
    const s = list[spanAt(list, cursor)];
    const where = s && !held && (timer !== undefined || (cursor > s.start && cursor < s.closeAt)) ? inside.guess(s, cursor) : "";
    guessed.hidden = !where;
    guessed.textContent = where && `estimated inside the ${where}`;
  }
  function drawInfo() {
    const f = full!,
      moved = ((shown.at(-1)?.close ?? f.avgCost) - (f.visibleBars.at(-1)?.close ?? f.avgCost)) * f.shares;
    const hasPriceOnlyTicks = approxRanges.some((a) => cursor >= a.firstTickAt && (cursor < a.end || !a.backfilled));
    const volNote = hasPriceOnlyTicks ? " · Live quote ticks omit tick volume (volume & VWAP approximate)" : "";
    const returnPct = f.returnPct === null ? null : f.returnPct + (100 * moved) / f.invested;
    info.textContent = incomplete
      ? `Position & P&L omitted (execution history incomplete)${volNote}`
      : `${f.shares} sh · Avg ${fmt(f.avgCost, digits)} · ${fmt(returnPct)}%${isSafe() ? "" : ` · Realized $${fmt(f.realized)} · Open $${fmt(f.unrealized === null ? null : f.unrealized + moved)}`}${volNote}`;
  }
  /** Draws the candles from the last one shown on. The numbers are those of a full draw at the same moment. */
  function drawTail() {
    const n = shown.length,
      till = spanAt(list, cursor);
    for (let k = Math.max(0, n - 1); k <= till; k++) {
      const b = candleAt(list[k], cursor, inside.candle),
        was = shown[k];
      if (!b) break;
      if (was && b.close === was.close && b.high === was.high && b.low === was.low && b.volume === was.volume && b.open === was.open) continue;
      shown[k] = b;
      const at = wallByTime.get(b.time)!;
      series.update({ ...b, time: at });
      if (volume.checked) hist.update(volumeOf(b));
      const values = linesOf(k, b);
      lines.forEach(({ input, line }, i) => input.checked && values[i] !== null && line.update({ time: at, value: values[i] }));
    }
    if (shown.length > n) drawFrame();
    drawTime();
    drawInfo();
  }
  function renderBody(keepView: boolean) {
    const ms = cursor;
    if (editingNote && editingNote.at_ms > ms) edit();
    const f = stateAt(r, ms, isSafe(), insideNow(), list);
    const bars = f.visibleBars;
    full = f;
    shown = [...bars];
    drawTime();
    series.setData(bars.map((b) => ({ ...b, time: wallByTime.get(b.time)! })));
    hist.setData(volume.checked ? bars.map(volumeOf) : []);
    lines.forEach(({ input, line }, i) =>
      line.setData(input.checked ? [f.vwap, f.ema9, f.ema20][i].flatMap((v, j) => (v === null ? [] : [{ time: wallByTime.get(bars[j].time)!, value: v }])) : []),
    );
    layer!.setData(visibleDrawings(r.drawings, ms, intra), [], null);
    drawFrame();
    for (const l of levels) series.removePriceLine(l);
    levels = f.visibleNotes.flatMap((n) =>
      n.kind === "level" && n.price ? [series.createPriceLine({ price: n.price, title: n.text, color: "#ffd35c" })] : [],
    );
    clear(marks);
    const executions = reveal.checked && tab === "Executions" ? r.executions : f.visibleExecutions;
    for (const e of executions) mark(Date.parse(e.at), e.side[0], e.side === "BUY" ? "#41d69a" : "#ff6577");
    for (const n of f.visibleNotes) mark(n.at_ms, "•", "#ffd35c");
    markers.setMarkers(
      f.visibleExecutions.flatMap((e) => {
        let i = bars.length - 1;
        const at = Date.parse(e.at);
        while (i >= 0 && Date.parse(bars[i].time) > at) i--;
        if (i < 0) return [];
        const buy = e.side === "BUY";
        return [
          {
            time: wallByTime.get(bars[i].time)!,
            position: buy ? ("belowBar" as const) : ("aboveBar" as const),
            shape: buy ? ("arrowUp" as const) : ("arrowDown" as const),
            color: buy ? "#41d69a" : "#ff6577",
            text: e.side,
          },
        ];
      }),
    );
    if (!keepView) chart!.timeScale().setVisibleLogicalRange({ from: Math.max(0, bars.length - 100) - 1, to: Math.max(20, bars.length + 3) });
    drawInfo();
    editor.hidden = tab !== "Notes";
    future.hidden = tab !== "Executions";
    for (const b of tabs.children) b.setAttribute("aria-pressed", String(b.textContent === tab));
    if (tab === "Notes")
      clear(
        content,
        ...f.visibleNotes.map((n) =>
          row(
            button(ny(n.at_ms), () => jump(n.at_ms)),
            n.tag,
            n.text,
            fmt(n.price, digits),
            button("Edit", () => edit(n)),
            button("Delete", async () => {
              if (await write("/notes/" + n.id + "/delete")) {
                r.notes = r.notes.filter((x) => x.id !== n.id);
                edit();
                render();
              }
            }),
          ),
        ),
      );
    else if (tab === "News")
      clear(
        content,
        ...r.news
          .filter((n) => Date.parse(n.published_at) <= ms)
          .map((n) =>
            row(
              nyTime(n.published_at),
              n.source,
              n.link && /^https?:\/\//i.test(n.link)
                ? h("a", { href: n.link, target: "_blank", rel: "noopener noreferrer" }, n.headline)
                : n.headline,
            ),
          ),
      );
    else
      clear(
        content,
        h(
          "table",
          { class: "dense" },
          h(
            "thead",
            {},
            h(
              "tr",
              {},
              ...[
                "NY Time",
                "Broker",
                "Mode",
                "Account",
                "Side",
                "Type",
                "Qty",
                "Filled",
                "Fill Price",
                "Limit",
                "Session",
                "State",
                "Fees",
                "Strategy",
              ].map((t) => h("th", {}, t)),
            ),
          ),
          h(
            "tbody",
            {},
            ...executions.map((e) =>
              h(
                "tr",
                { onclick: () => jump(Date.parse(e.at)), title: e.src },
                ...[
                  ny(Date.parse(e.at)),
                  e.broker,
                  e.mode,
                  isSafe() ? "" : e.account,
                  e.side,
                  e.order_type,
                  e.qty,
                  e.filled_qty,
                  e.price,
                  reveal.checked && e.latest_limit_price != null
                    ? e.limit_price != null && e.limit_price !== e.latest_limit_price
                      ? `${e.limit_price} → ${e.latest_limit_price}`
                      : e.limit_price != null
                        ? e.limit_price
                        : `Latest ${e.latest_limit_price}`
                    : e.limit_price,
                  e.session,
                  reveal.checked && e.latest_state ? `${e.state} → ${e.latest_state}` : e.state,
                  e.commission,
                  e.strategy,
                ].map((v) => h("td", { class: v === "BUY" ? "ok" : v === "SELL" ? "bad" : "" }, v ?? "—")),
              ),
            ),
          ),
        ),
      );
  }
  function render(keepView: unknown = false) {
    try {
      renderBody(keepView === true);
    } catch (err) {
      pause();
      if (!safe.checked) {
        safe.checked = true;
        markMetaDirty();
      }
      onSafeChange(true);
      clear(marks);
      clear(content, h("span", { class: "bad" }, err instanceof Error ? err.message : "Failed to render replay"));
      clear(info, "Replay failed cleanly in Stream-Safe mode.");
    }
  }
  function dispose() {
    disposed = true;
    pause();
    if (keyAttached) {
      window.removeEventListener("keydown", key);
      keyAttached = false;
    }
    layer?.dispose();
    layer = undefined;
    chart?.remove();
    chart = undefined;
  }
  try {
    chart = createChart(box, {
      autoSize: true,
      layout: { background: { type: ColorType.Solid, color: "#10151c" }, textColor: "#a6b3c2" },
      grid: { vertLines: { color: "#1b2631" }, horzLines: { color: "#1b2631" } },
      timeScale: { timeVisible: true },
    });
    series = chart.addSeries(CandlestickSeries, digits > 2 ? { priceFormat: { type: "price", precision: digits, minMove: 10 ** -digits } } : {});
    markers = createSeriesMarkers(series, []);
    hist = chart.addSeries(HistogramSeries, { priceScaleId: "volume", priceLineVisible: false, lastValueVisible: false });
    // The candles end over the volume, not behind it.
    series.priceScale().applyOptions({ scaleMargins: { top: 0.08, bottom: 0.2 } });
    hist.priceScale().applyOptions({ scaleMargins: { top: 0.84, bottom: 0 } });
    lines = [vwap, ema9, ema20].map((input, i) => ({
      input,
      line: chart!.addSeries(LineSeries, {
        color: ["#ffc35e", "#63afff", "#ca96ff"][i],
        lineWidth: 1,
        priceLineVisible: false,
        lastValueVisible: false,
      }),
    }));
    layer = new DrawingLayer(box, chart, series, [], { onDraft() {}, onMove() {}, onSelect() {} });
    const walls = r.bars.map((b) => nyWall(Date.parse(b.time)) as UTCTimestamp);
    const drawingTimes = walls.map((w) => new Date(w * 1000).toISOString().slice(0, intra ? 16 : 10));
    wallByTime = new Map(r.bars.map((b, i) => [b.time, walls[i]]));
    drawingTimeByTime = new Map(r.bars.map((b, i) => [b.time, drawingTimes[i]]));
    if (r.capture_mode === "live") {
      const tickTimes = r.ticks
        .map((t) => ({ at: Date.parse(t.at), hasVol: typeof t.volume === "number" && t.volume > 0 }))
        .filter((t) => Number.isFinite(t.at) && !t.hasVol)
        .map((t) => t.at)
        .sort((a, b) => a - b);
      let ti = 0;
      for (let i = 0; i < r.bars.length; i++) {
        const b = r.bars[i];
        const bs = Date.parse(b.time);
        const nextStart = i + 1 < r.bars.length ? Date.parse(r.bars[i + 1].time) : Infinity;
        const be = Math.min(nextStart, barEndMs(bs, r.bar_size));
        while (ti < tickTimes.length && tickTimes[ti] < bs) ti++;
        if (ti < tickTimes.length && tickTimes[ti] < be) {
          approxRanges.push({ firstTickAt: tickTimes[ti], end: be, backfilled: b.volume > (b.baseline?.volume ?? 0) });
        }
      }
    }
    window.addEventListener("keydown", key);
    keyAttached = true;
    edit();
    renderBody(false);
  } catch (err) {
    dispose();
    onSafeChange(true);
    throw err;
  }
  return {
    setSafe(on: boolean) {
      safe.checked = lockedSafe || on;
      markMetaDirty();
      render();
    },
    dispose,
  };
}
