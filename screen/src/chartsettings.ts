import { errorOf, get, post } from "./api";
import { PRIOR_KEYS, type PriorKey } from "./chartdata";

export const CHART_SETTINGS_VERSION = 1;
export const CHART_SETTINGS_BODY_MAX = 16 * 1024;
export const CHART_SETTINGS_STORAGE_KEY = "chart.settings.v1";

// The server keeps its own copy of these bounds and allowlists (crates/web/src/chart_settings.rs).
export const READOUT_STYLES = ["top_bar", "floating_box", "both"] as const;
export type ReadoutStyle = (typeof READOUT_STYLES)[number];

export const CANDLE_SPACINGS = ["tight", "normal", "wide"] as const;
export type CandleSpacing = (typeof CANDLE_SPACINGS)[number];

export const VOLUME_PLACEMENTS = ["separate_pane", "overlaid", "off"] as const;
export type VolumePlacement = (typeof VOLUME_PLACEMENTS)[number];

export const GRID_MODES = ["both", "horizontal", "vertical", "off"] as const;
export type GridMode = (typeof GRID_MODES)[number];

export const BACKGROUND_PRESETS = ["#000000", "#0b0d10", "#11161d"] as const;
export type BackgroundPreset = (typeof BACKGROUND_PRESETS)[number];

export const SHADING_STRENGTHS = ["subtle", "medium"] as const;
export type ShadingStrength = (typeof SHADING_STRENGTHS)[number];

export const CANDLE_PRESETS = ["green_red", "cyan_orange", "white_amber"] as const;
export type CandlePreset = (typeof CANDLE_PRESETS)[number];

export const TRADE_LABEL_PLACEMENTS = ["left", "right"] as const;
export type TradeLabelPlacement = (typeof TRADE_LABEL_PLACEMENTS)[number];

export const SESSION_HOURS_MODES = ["regular", "extended", "overnight"] as const;
export type SessionHoursMode = (typeof SESSION_HOURS_MODES)[number];

export const SCALE_MODES = ["linear", "logarithmic"] as const;
export type ScaleMode = (typeof SCALE_MODES)[number];

export const PRICE_ADJUSTMENTS = ["as_traded", "dividend_adjusted"] as const;
export type PriceAdjustment = (typeof PRICE_ADJUSTMENTS)[number];

export interface ChartDisplaySettings {
  crosshair: boolean;
  readoutStyle: ReadoutStyle;
  candleSpacing: CandleSpacing;
  highLowMarks: boolean;
  volumePlacement: VolumePlacement;
  sessionMarkers: boolean;
  newsMarkers: boolean;
}

export interface ChartAppearanceSettings {
  grid: GridMode;
  watermark: boolean;
  background: BackgroundPreset;
  preMarketShading: boolean;
  afterHoursShading: boolean;
  overnightShading: boolean;
  shadingStrength: ShadingStrength;
  candlePreset: CandlePreset;
  liveOpenBarHighlight: boolean;
}

export interface ChartTradeSettings {
  costBasisLine: boolean;
  openOrderLines: boolean;
  optionPositions: boolean;
  labelPlacement: TradeLabelPlacement;
}

export interface ChartAxisSettings {
  sessionHours: SessionHoursMode;
  scaleMode: ScaleMode;
  priceAdjustment: PriceAdjustment;
  barCloseCountdown: boolean;
  lastIndicatorValues: boolean;
  bidAskLines: boolean;
  openPrevCloseLines: boolean;
}

export interface ChartSettings {
  version: 1;
  display: ChartDisplaySettings;
  appearance: ChartAppearanceSettings;
  trade: ChartTradeSettings;
  axis: ChartAxisSettings;
}

export interface PartialChartSettings {
  version?: 1;
  display?: Partial<ChartDisplaySettings>;
  appearance?: Partial<ChartAppearanceSettings>;
  trade?: Partial<ChartTradeSettings>;
  axis?: Partial<ChartAxisSettings>;
  /** The prior highs and lows ticked in the chart's own menu; not one of the dialog's settings. */
  prior?: Partial<Record<PriorKey, boolean>>;
  [ext: string]: unknown;
}

export const CANDLE_SPACING_PX: Record<CandleSpacing, number> = {
  tight: 4,
  normal: 6,
  wide: 11,
};

export const BACKGROUND_PRESET_LABELS: Record<BackgroundPreset, string> = {
  "#000000": "Pure Black (#000000)",
  "#0b0d10": "Deep Charcoal (#0b0d10)",
  "#11161d": "Midnight Slate (#11161d)",
};

export interface CandlePalette {
  up: string;
  down: string;
  volUp: string;
  volDown: string;
  histUp: string;
  histDown: string;
  baseTop1: string;
  baseTop2: string;
  baseBot1: string;
  baseBot2: string;
  label: string;
}

export const CANDLE_PALETTES: Record<CandlePreset, CandlePalette> = {
  green_red: {
    up: "#5fd38d",
    down: "#ff7b72",
    volUp: "rgba(95,211,141,0.45)",
    volDown: "rgba(255,123,114,0.45)",
    histUp: "rgba(95,211,141,0.5)",
    histDown: "rgba(255,123,114,0.5)",
    baseTop1: "rgba(95,211,141,0.25)",
    baseTop2: "rgba(95,211,141,0.03)",
    baseBot1: "rgba(255,123,114,0.03)",
    baseBot2: "rgba(255,123,114,0.25)",
    label: "Green / Red",
  },
  cyan_orange: {
    up: "#5fd3ff",
    down: "#ff9e3d",
    volUp: "rgba(95,211,255,0.45)",
    volDown: "rgba(255,158,61,0.45)",
    histUp: "rgba(95,211,255,0.5)",
    histDown: "rgba(255,158,61,0.5)",
    baseTop1: "rgba(95,211,255,0.25)",
    baseTop2: "rgba(95,211,255,0.03)",
    baseBot1: "rgba(255,158,61,0.03)",
    baseBot2: "rgba(255,158,61,0.25)",
    label: "Cyan / Orange",
  },
  white_amber: {
    up: "#e6e6e6",
    down: "#ffb000",
    volUp: "rgba(230,230,230,0.45)",
    volDown: "rgba(255,176,0,0.45)",
    histUp: "rgba(230,230,230,0.5)",
    histDown: "rgba(255,176,0,0.5)",
    baseTop1: "rgba(230,230,230,0.25)",
    baseTop2: "rgba(230,230,230,0.03)",
    baseBot1: "rgba(255,176,0,0.03)",
    baseBot2: "rgba(255,176,0,0.25)",
    label: "White / Amber",
  },
};

export const DEFAULT_CHART_SETTINGS: ChartSettings = {
  version: 1,
  display: {
    crosshair: true,
    readoutStyle: "top_bar",
    candleSpacing: "normal",
    highLowMarks: false,
    volumePlacement: "separate_pane",
    sessionMarkers: false,
    newsMarkers: false,
  },
  appearance: {
    grid: "both",
    watermark: false,
    background: "#000000",
    preMarketShading: false,
    afterHoursShading: false,
    overnightShading: false,
    shadingStrength: "subtle",
    candlePreset: "green_red",
    liveOpenBarHighlight: false,
  },
  trade: {
    costBasisLine: false,
    openOrderLines: false,
    optionPositions: false,
    labelPlacement: "left",
  },
  axis: {
    sessionHours: "regular",
    scaleMode: "linear",
    priceAdjustment: "as_traded",
    barCloseCountdown: false,
    lastIndicatorValues: false,
    bidAskLines: false,
    openPrevCloseLines: false,
  },
};

export const SERVER_UNREACHABLE_WORDS = "Saved chart defaults could not be read: using built-in defaults.";

const INVISIBLE = /[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2060-\u2069\ufeff]/;
const BAD_KEYS = new Set(["__proto__", "constructor", "prototype"]);
const hasOwn = (obj: object, k: string): boolean => Object.prototype.hasOwnProperty.call(obj, k);
const ownVal = (obj: Record<string, unknown>, k: string): unknown => (hasOwn(obj, k) ? obj[k] : undefined);
const isPlainStr = (s: string): boolean => !INVISIBLE.test(s);
const cpLen = (s: string): number => [...s].length;

export function cloneChartSettings(s: ChartSettings): ChartSettings {
  return {
    version: 1,
    display: { ...s.display },
    appearance: { ...s.appearance },
    trade: { ...s.trade },
    axis: { ...s.axis },
  };
}

type FieldRule =
  | { kind: "bool" }
  | { kind: "enum"; allowed: readonly string[]; desc: string };

const SECTION_RULES: Record<"display" | "appearance" | "trade" | "axis", Record<string, FieldRule>> = {
  display: {
    crosshair: { kind: "bool" },
    readoutStyle: { kind: "enum", allowed: READOUT_STYLES, desc: "must be top_bar, floating_box or both" },
    candleSpacing: { kind: "enum", allowed: CANDLE_SPACINGS, desc: "must be tight, normal or wide" },
    highLowMarks: { kind: "bool" },
    volumePlacement: { kind: "enum", allowed: VOLUME_PLACEMENTS, desc: "must be separate_pane, overlaid or off" },
    sessionMarkers: { kind: "bool" },
    newsMarkers: { kind: "bool" },
  },
  appearance: {
    grid: { kind: "enum", allowed: GRID_MODES, desc: "must be both, horizontal, vertical or off" },
    watermark: { kind: "bool" },
    background: { kind: "enum", allowed: BACKGROUND_PRESETS, desc: "must be an allowlisted background colour (#000000, #0b0d10, #11161d)" },
    preMarketShading: { kind: "bool" },
    afterHoursShading: { kind: "bool" },
    overnightShading: { kind: "bool" },
    shadingStrength: { kind: "enum", allowed: SHADING_STRENGTHS, desc: "must be subtle or medium" },
    candlePreset: { kind: "enum", allowed: CANDLE_PRESETS, desc: "must be an allowlisted candle colour preset (green_red, cyan_orange, white_amber)" },
    liveOpenBarHighlight: { kind: "bool" },
  },
  trade: {
    costBasisLine: { kind: "bool" },
    openOrderLines: { kind: "bool" },
    optionPositions: { kind: "bool" },
    labelPlacement: { kind: "enum", allowed: TRADE_LABEL_PLACEMENTS, desc: "must be left or right" },
  },
  axis: {
    sessionHours: { kind: "enum", allowed: SESSION_HOURS_MODES, desc: "must be regular, extended or overnight" },
    scaleMode: { kind: "enum", allowed: SCALE_MODES, desc: "must be linear or logarithmic" },
    priceAdjustment: { kind: "enum", allowed: PRICE_ADJUSTMENTS, desc: "must be as_traded or dividend_adjusted" },
    barCloseCountdown: { kind: "bool" },
    lastIndicatorValues: { kind: "bool" },
    bidAskLines: { kind: "bool" },
    openPrevCloseLines: { kind: "bool" },
  },
};

const SECTION_NAMES = ["display", "appearance", "trade", "axis"] as const;
type SectionName = (typeof SECTION_NAMES)[number];

function validateSection(sec: SectionName, raw: unknown, requireAll: boolean, out: string[]) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    out.push(`${sec} must be an object`);
    return;
  }
  const obj = raw as Record<string, unknown>;
  const rules = SECTION_RULES[sec];
  for (const k of Object.keys(obj)) {
    if (BAD_KEYS.has(k)) {
      out.push(`${sec} has a disallowed key`);
      continue;
    }
    const rule = rules[k];
    if (!rule) {
      out.push(`${sec}.${k.slice(0, 24)} is not a known ${sec} setting`);
      continue;
    }
    const val = ownVal(obj, k);
    if (val === undefined) continue;
    if (rule.kind === "bool") {
      if (typeof val !== "boolean") out.push(`${sec}.${k} must be true or false`);
    } else if (typeof val !== "string" || !rule.allowed.includes(val)) {
      out.push(`${sec}.${k} ${rule.desc}`);
    }
  }
  if (requireAll) {
    for (const k of Object.keys(rules)) {
      if (!hasOwn(obj, k) || ownVal(obj, k) === undefined) {
        out.push(`${sec}.${k} is required`);
      }
    }
  }
}

function checkExtensionTree(root: unknown): string | null {
  const stack: { v: unknown; d: number }[] = [{ v: root, d: 0 }];
  let nodes = 0;
  while (stack.length > 0) {
    const { v, d } = stack.pop()!;
    if (++nodes > 20_000) return "chart settings have too many nested items";
    if (v === null || v === undefined || typeof v === "boolean") continue;
    if (typeof v === "number") {
      if (!Number.isFinite(v)) return "chart settings numbers must be finite";
      continue;
    }
    if (typeof v === "string") {
      if (!isPlainStr(v)) return "chart settings text cannot contain control characters";
      continue;
    }
    if (typeof v !== "object") return "chart settings contain an unsupported value";
    if (d > 16) return "chart settings are nested too deeply";
    if (Array.isArray(v)) {
      if (nodes + v.length > 20_000) return "chart settings have too many nested items";
      for (let i = 0; i < v.length; i++) {
        const item = v[i];
        if (item && typeof item === "object") stack.push({ v: item, d: d + 1 });
        else {
          nodes++;
          if (typeof item === "number" && !Number.isFinite(item)) return "chart settings numbers must be finite";
          if (typeof item === "string" && !isPlainStr(item)) return "chart settings text cannot contain control characters";
        }
      }
      continue;
    }
    const keys = Object.keys(v);
    if (nodes + keys.length > 20_000) return "chart settings have too many nested items";
    for (const k of keys) {
      if (BAD_KEYS.has(k) || !isPlainStr(k)) return "chart settings have disallowed object keys";
      const child = (v as Record<string, unknown>)[k];
      if (child && typeof child === "object") stack.push({ v: child, d: d + 1 });
      else {
        nodes++;
        if (typeof child === "number" && !Number.isFinite(child)) return "chart settings numbers must be finite";
        if (typeof child === "string" && !isPlainStr(child)) return "chart settings text cannot contain control characters";
      }
    }
  }
  return null;
}

export function partialChartSettingsProblems(raw: unknown): string[] {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return ["its chart settings must be an object"];
  }
  const treeErr = checkExtensionTree(raw);
  if (treeErr) return [treeErr];
  const out: string[] = [];
  const o = raw as Record<string, unknown>;
  if (hasOwn(o, "version") && ownVal(o, "version") !== undefined) {
    const v = ownVal(o, "version");
    if (typeof v !== "number" || !Number.isInteger(v)) {
      out.push("chart settings version must be 1");
    } else if (v > CHART_SETTINGS_VERSION) {
      out.push(`chart settings version ${v} is newer than this program reads (${CHART_SETTINGS_VERSION})`);
    } else if (v !== CHART_SETTINGS_VERSION) {
      out.push(`chart settings version must be ${CHART_SETTINGS_VERSION}`);
    }
  }
  for (const sec of SECTION_NAMES) {
    if (hasOwn(o, sec) && ownVal(o, sec) !== undefined) {
      validateSection(sec, ownVal(o, sec), false, out);
    }
  }
  return out;
}

export function chartSettingsProblems(raw: unknown): string[] {
  const out: string[] = [];
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return ["chart settings must be a JSON object"];
  }
  let serialized = "";
  try {
    serialized = JSON.stringify(raw) ?? "";
  } catch {
    return ["chart settings must be valid JSON"];
  }
  if (cpLen(serialized) > CHART_SETTINGS_BODY_MAX) {
    out.push(`chart settings are at most ${CHART_SETTINGS_BODY_MAX / 1024} KB`);
  }
  const treeErr = checkExtensionTree(raw);
  if (treeErr) out.push(treeErr);
  const o = raw as Record<string, unknown>;
  const ver = ownVal(o, "version");
  if (typeof ver !== "number" || !Number.isInteger(ver)) {
    out.push(`the version must be ${CHART_SETTINGS_VERSION}`);
  } else if (ver > CHART_SETTINGS_VERSION) {
    out.push(`version ${ver} is newer than this program reads (${CHART_SETTINGS_VERSION})`);
  } else if (ver !== CHART_SETTINGS_VERSION) {
    out.push(`the version must be ${CHART_SETTINGS_VERSION}`);
  }
  for (const k of Object.keys(o)) {
    if (k === "version") continue;
    if (!SECTION_NAMES.includes(k as SectionName)) {
      out.push(`"${k.slice(0, 24)}" is not a chart settings section`);
    }
  }
  for (const sec of SECTION_NAMES) {
    if (!hasOwn(o, sec)) out.push(`${sec} is required`);
    else validateSection(sec, ownVal(o, sec), true, out);
  }
  return out;
}

export function parseStoredChartSettings(raw: unknown): ChartSettings | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const o = raw as Record<string, unknown>;
  if (ownVal(o, "version") !== CHART_SETTINGS_VERSION) return null;
  const probs: string[] = [];
  for (const sec of SECTION_NAMES) {
    if (hasOwn(o, sec) && ownVal(o, sec) !== undefined) {
      validateSection(sec, ownVal(o, sec), false, probs);
    }
  }
  if (probs.length > 0) return null;
  return resolveChartSettings(o as PartialChartSettings, DEFAULT_CHART_SETTINGS);
}

export function resolveChartSettings(
  overrides?: PartialChartSettings | null,
  globalDefaults: ChartSettings = DEFAULT_CHART_SETTINGS,
): ChartSettings {
  const base = cloneChartSettings(DEFAULT_CHART_SETTINGS);
  const apply = (src?: PartialChartSettings | ChartSettings | null) => {
    if (!src || typeof src !== "object" || Array.isArray(src)) return;
    for (const sec of SECTION_NAMES) {
      const sObj = (src as Record<string, unknown>)[sec];
      if (!sObj || typeof sObj !== "object" || Array.isArray(sObj)) continue;
      const rules = SECTION_RULES[sec];
      const target = base[sec] as unknown as Record<string, unknown>;
      for (const [k, rule] of Object.entries(rules)) {
        if (!hasOwn(sObj, k)) continue;
        const val = (sObj as Record<string, unknown>)[k];
        if (rule.kind === "bool" && typeof val === "boolean") target[k] = val;
        else if (rule.kind === "enum" && typeof val === "string" && rule.allowed.includes(val)) target[k] = val;
      }
    }
  };
  apply(globalDefaults);
  apply(overrides ?? null);
  return base;
}

export function diffChartSettings(desired: ChartSettings, base: ChartSettings = getGlobalChartSettings()): PartialChartSettings | undefined {
  const out: PartialChartSettings = {};
  for (const sec of SECTION_NAMES) {
    const sub: Record<string, unknown> = {};
    const dSec = desired[sec] as unknown as Record<string, unknown>;
    const bSec = base[sec] as unknown as Record<string, unknown>;
    for (const k of Object.keys(SECTION_RULES[sec])) {
      if (dSec[k] !== bSec[k]) sub[k] = dSec[k];
    }
    if (Object.keys(sub).length > 0) (out as Record<string, unknown>)[sec] = sub;
  }
  return isEmptyPartialSettings(out) ? undefined : out;
}

/** The prior highs and lows ticked in settings from anywhere. */
export function priorOf(raw: unknown): PriorKey[] {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return [];
  return PRIOR_KEYS.filter((k) => ownVal(raw as Record<string, unknown>, k) === true);
}
export const priorSection = (on: Iterable<PriorKey>): { prior?: Partial<Record<PriorKey, boolean>> } => {
  const keys = [...on];
  return keys.length ? { prior: Object.fromEntries(PRIOR_KEYS.filter((k) => keys.includes(k)).map((k) => [k, true])) } : {};
};

export function cleanPartialChartSettings(raw: unknown): PartialChartSettings | undefined {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return undefined;
  if (partialChartSettingsProblems(raw).length > 0) return undefined;
  const o = raw as Record<string, unknown>;
  const out: PartialChartSettings = {};
  if (ownVal(o, "version") === CHART_SETTINGS_VERSION) out.version = 1;
  for (const sec of SECTION_NAMES) {
    const sObj = ownVal(o, sec);
    if (!sObj || typeof sObj !== "object" || Array.isArray(sObj)) continue;
    const cleaned: Record<string, unknown> = {};
    const rules = SECTION_RULES[sec];
    for (const [k, rule] of Object.entries(rules)) {
      if (!hasOwn(sObj, k)) continue;
      const val = (sObj as Record<string, unknown>)[k];
      if (rule.kind === "bool" && typeof val === "boolean") cleaned[k] = val;
      else if (rule.kind === "enum" && typeof val === "string" && rule.allowed.includes(val)) cleaned[k] = val;
    }
    if (Object.keys(cleaned).length > 0) (out as Record<string, unknown>)[sec] = cleaned;
  }
  Object.assign(out, priorSection(priorOf(ownVal(o, "prior"))));
  return isEmptyPartialSettings(out) ? undefined : out;
}

export function isEmptyPartialSettings(p: PartialChartSettings | null | undefined): boolean {
  if (!p || typeof p !== "object") return true;
  for (const sec of SECTION_NAMES) {
    const sub = (p as Record<string, unknown>)[sec];
    if (sub && typeof sub === "object" && !Array.isArray(sub) && Object.keys(sub).length > 0) return false;
  }
  for (const k of Object.keys(p)) {
    if (k !== "version" && p[k] !== undefined && !SECTION_NAMES.includes(k as SectionName)) return false;
  }
  return true;
}

interface CodecEntry {
  code: string;
  sec: SectionName;
  key: string;
  rule: FieldRule;
}

const CODEC: CodecEntry[] = [
  { code: "dc", sec: "display", key: "crosshair", rule: SECTION_RULES.display.crosshair },
  { code: "dr", sec: "display", key: "readoutStyle", rule: SECTION_RULES.display.readoutStyle },
  { code: "ds", sec: "display", key: "candleSpacing", rule: SECTION_RULES.display.candleSpacing },
  { code: "dh", sec: "display", key: "highLowMarks", rule: SECTION_RULES.display.highLowMarks },
  { code: "dv", sec: "display", key: "volumePlacement", rule: SECTION_RULES.display.volumePlacement },
  { code: "dm", sec: "display", key: "sessionMarkers", rule: SECTION_RULES.display.sessionMarkers },
  { code: "dn", sec: "display", key: "newsMarkers", rule: SECTION_RULES.display.newsMarkers },
  { code: "ag", sec: "appearance", key: "grid", rule: SECTION_RULES.appearance.grid },
  { code: "aw", sec: "appearance", key: "watermark", rule: SECTION_RULES.appearance.watermark },
  { code: "ab", sec: "appearance", key: "background", rule: SECTION_RULES.appearance.background },
  { code: "ap", sec: "appearance", key: "preMarketShading", rule: SECTION_RULES.appearance.preMarketShading },
  { code: "aa", sec: "appearance", key: "afterHoursShading", rule: SECTION_RULES.appearance.afterHoursShading },
  { code: "ao", sec: "appearance", key: "overnightShading", rule: SECTION_RULES.appearance.overnightShading },
  { code: "as", sec: "appearance", key: "shadingStrength", rule: SECTION_RULES.appearance.shadingStrength },
  { code: "ac", sec: "appearance", key: "candlePreset", rule: SECTION_RULES.appearance.candlePreset },
  { code: "al", sec: "appearance", key: "liveOpenBarHighlight", rule: SECTION_RULES.appearance.liveOpenBarHighlight },
  { code: "tc", sec: "trade", key: "costBasisLine", rule: SECTION_RULES.trade.costBasisLine },
  { code: "to", sec: "trade", key: "openOrderLines", rule: SECTION_RULES.trade.openOrderLines },
  { code: "tp", sec: "trade", key: "optionPositions", rule: SECTION_RULES.trade.optionPositions },
  { code: "tl", sec: "trade", key: "labelPlacement", rule: SECTION_RULES.trade.labelPlacement },
  { code: "xh", sec: "axis", key: "sessionHours", rule: SECTION_RULES.axis.sessionHours },
  { code: "xs", sec: "axis", key: "scaleMode", rule: SECTION_RULES.axis.scaleMode },
  { code: "xa", sec: "axis", key: "priceAdjustment", rule: SECTION_RULES.axis.priceAdjustment },
  { code: "xc", sec: "axis", key: "barCloseCountdown", rule: SECTION_RULES.axis.barCloseCountdown },
  { code: "xi", sec: "axis", key: "lastIndicatorValues", rule: SECTION_RULES.axis.lastIndicatorValues },
  { code: "xb", sec: "axis", key: "bidAskLines", rule: SECTION_RULES.axis.bidAskLines },
  { code: "xo", sec: "axis", key: "openPrevCloseLines", rule: SECTION_RULES.axis.openPrevCloseLines },
];

const PRIOR_CODE = "pr";
const CODEC_BY_CODE = new Map<string, CodecEntry>(CODEC.map((e) => [e.code, e]));

export function encodeCompactSettings(p: PartialChartSettings | null | undefined): string {
  if (!p || typeof p !== "object") return "";
  const parts: string[] = [];
  for (const e of CODEC) {
    const secObj = (p as Record<string, unknown>)[e.sec];
    if (!secObj || typeof secObj !== "object" || Array.isArray(secObj) || !hasOwn(secObj, e.key)) continue;
    const v = (secObj as Record<string, unknown>)[e.key];
    if (e.rule.kind === "bool" && typeof v === "boolean") {
      parts.push(`${e.code}.${v ? "1" : "0"}`);
    } else if (e.rule.kind === "enum" && typeof v === "string" && e.rule.allowed.includes(v)) {
      const encVal = v.startsWith("#") ? v.slice(1) : v;
      parts.push(`${e.code}.${encVal}`);
    }
  }
  const prior = priorOf(p.prior);
  if (prior.length) parts.push(`${PRIOR_CODE}.${prior.join("_")}`);
  return parts.join("-");
}

export function decodeCompactSettings(raw: string | null | undefined): PartialChartSettings | undefined {
  if (!raw || typeof raw !== "string") return undefined;
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 512) return undefined;
  const out: PartialChartSettings = {};
  for (const token of trimmed.split("-")) {
    const dot = token.indexOf(".");
    if (dot <= 0) continue;
    const code = token.slice(0, dot);
    const valStr = token.slice(dot + 1);
    if (code === PRIOR_CODE) {
      const keys = valStr.split("_");
      Object.assign(out, priorSection(PRIOR_KEYS.filter((k) => keys.includes(k))));
      continue;
    }
    const entry = CODEC_BY_CODE.get(code);
    if (!entry) continue;
    let parsed: unknown;
    if (entry.rule.kind === "bool") {
      if (valStr === "1") parsed = true;
      else if (valStr === "0") parsed = false;
      else continue;
    } else {
      const candidate = entry.key === "background" && !valStr.startsWith("#") ? `#${valStr}` : valStr;
      if (!entry.rule.allowed.includes(candidate)) continue;
      parsed = candidate;
    }
    const secObj = ((out as Record<string, unknown>)[entry.sec] as Record<string, unknown> | undefined) ?? {};
    secObj[entry.key] = parsed;
    (out as Record<string, unknown>)[entry.sec] = secObj;
  }
  return isEmptyPartialSettings(out) ? undefined : out;
}

let cachedGlobal: ChartSettings | null = null;
let serverLoadedAt = 0;
let serverUnreachableMessage: string | null = null;
let serverHasSavedRow = false;
let inFlightLoad: Promise<ChartSettings> | null = null;
let getSeq = 0;
let appliedGetSeq = 0;
let writeSeq = 0;
let lastSeenFetch: unknown = null;
const listeners = new Set<() => void>();

function readLocalCache(): ChartSettings | null {
  try {
    const raw = localStorage.getItem(CHART_SETTINGS_STORAGE_KEY);
    if (!raw) return null;
    return parseStoredChartSettings(JSON.parse(raw));
  } catch {
    return null;
  }
}

function writeLocalCache(s: ChartSettings | null) {
  try {
    if (s) localStorage.setItem(CHART_SETTINGS_STORAGE_KEY, JSON.stringify(s));
    else localStorage.removeItem(CHART_SETTINGS_STORAGE_KEY);
  } catch {
  }
}

function syncTestEnv() {
  const curFetch = (globalThis as { fetch?: unknown }).fetch ?? null;
  if (lastSeenFetch !== null && curFetch !== lastSeenFetch) {
    cachedGlobal = null;
    serverLoadedAt = 0;
    serverUnreachableMessage = null;
    serverHasSavedRow = false;
    inFlightLoad = null;
    getSeq = 0;
    appliedGetSeq = 0;
    writeSeq = 0;
  }
  lastSeenFetch = curFetch;
}

function notifyListeners() {
  for (const fn of [...listeners]) fn();
}

export function getGlobalChartSettings(): ChartSettings {
  syncTestEnv();
  if (serverUnreachableMessage !== null) {
    return cloneChartSettings(DEFAULT_CHART_SETTINGS);
  }
  if (cachedGlobal) return cloneChartSettings(cachedGlobal);
  const fromLocal = readLocalCache();
  if (fromLocal) {
    cachedGlobal = fromLocal;
    return cloneChartSettings(fromLocal);
  }
  return cloneChartSettings(DEFAULT_CHART_SETTINGS);
}

export function getChartSettingsServerMessage(): string | null {
  syncTestEnv();
  return serverUnreachableMessage;
}

export function hasSavedGlobalChartSettings(): boolean {
  syncTestEnv();
  return serverHasSavedRow;
}

export function subscribeGlobalChartSettings(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export async function loadGlobalChartSettings(force = false): Promise<ChartSettings> {
  syncTestEnv();
  const fetchAtStart = lastSeenFetch;
  const mySeq = ++getSeq;
  const writeAtStart = writeSeq;
  if (!force && inFlightLoad) return inFlightLoad;
  if (!force && serverLoadedAt > 0 && Date.now() - serverLoadedAt < 10_000 && serverUnreachableMessage === null && cachedGlobal) {
    return cloneChartSettings(cachedGlobal);
  }
  let run: Promise<ChartSettings> | null = null;
  run = (async (): Promise<ChartSettings> => {
    try {
      const r = await get("/api/chart-settings");
      if (fetchAtStart !== ((globalThis as { fetch?: unknown }).fetch ?? null)) {
        return getGlobalChartSettings();
      }
      if (writeSeq !== writeAtStart || appliedGetSeq > mySeq) return getGlobalChartSettings();
      appliedGetSeq = mySeq;
      const err = errorOf(r);
      if (err) {
        if (r.status === 404 && r.data?.error === "no such endpoint" && readLocalCache() === null) {
          cachedGlobal = cloneChartSettings(DEFAULT_CHART_SETTINGS);
          serverHasSavedRow = false;
          serverUnreachableMessage = null;
          serverLoadedAt = Date.now();
          notifyListeners();
          return cloneChartSettings(DEFAULT_CHART_SETTINGS);
        }
        cachedGlobal = cloneChartSettings(DEFAULT_CHART_SETTINGS);
        serverHasSavedRow = false;
        serverUnreachableMessage = SERVER_UNREACHABLE_WORDS;
        serverLoadedAt = Date.now();
        notifyListeners();
        return cloneChartSettings(DEFAULT_CHART_SETTINGS);
      }
      const rawSettings = r.data?.settings;
      if (rawSettings === null || rawSettings === undefined) {
        cachedGlobal = cloneChartSettings(DEFAULT_CHART_SETTINGS);
        serverHasSavedRow = false;
        serverUnreachableMessage = null;
        serverLoadedAt = Date.now();
        writeLocalCache(null);
        notifyListeners();
        return cloneChartSettings(cachedGlobal);
      }
      const parsed = parseStoredChartSettings(rawSettings);
      if (!parsed) {
        cachedGlobal = cloneChartSettings(DEFAULT_CHART_SETTINGS);
        serverHasSavedRow = false;
        serverUnreachableMessage = SERVER_UNREACHABLE_WORDS;
        serverLoadedAt = Date.now();
        notifyListeners();
        return cloneChartSettings(DEFAULT_CHART_SETTINGS);
      }
      cachedGlobal = parsed;
      serverHasSavedRow = true;
      serverUnreachableMessage = null;
      serverLoadedAt = Date.now();
      writeLocalCache(parsed);
      notifyListeners();
      return cloneChartSettings(parsed);
    } catch {
      if (writeSeq !== writeAtStart || appliedGetSeq > mySeq) return getGlobalChartSettings();
      appliedGetSeq = mySeq;
      cachedGlobal = cloneChartSettings(DEFAULT_CHART_SETTINGS);
      serverHasSavedRow = false;
      serverUnreachableMessage = SERVER_UNREACHABLE_WORDS;
      serverLoadedAt = Date.now();
      notifyListeners();
      return cloneChartSettings(DEFAULT_CHART_SETTINGS);
    } finally {
      if (inFlightLoad === run) inFlightLoad = null;
    }
  })();
  inFlightLoad = run;
  return run;
}

export async function saveGlobalChartSettings(
  next: ChartSettings,
): Promise<{ ok: true; settings: ChartSettings } | { ok: false; error: string }> {
  syncTestEnv();
  const problems = chartSettingsProblems(next);
  if (problems.length > 0) {
    return { ok: false, error: problems.join("; ") };
  }
  const r = await post("/api/chart-settings", next);
  const err = errorOf(r);
  if (err) {
    return { ok: false, error: String(err) };
  }
  const saved = parseStoredChartSettings(r.data?.settings ?? next) ?? cloneChartSettings(next);
  writeSeq++;
  cachedGlobal = saved;
  serverHasSavedRow = true;
  serverUnreachableMessage = null;
  serverLoadedAt = Date.now();
  writeLocalCache(saved);
  notifyListeners();
  return { ok: true, settings: cloneChartSettings(saved) };
}

export function setGlobalChartSettingsFromPeer(next: ChartSettings) {
  const parsed = parseStoredChartSettings(next);
  if (!parsed) return;
  writeSeq++;
  cachedGlobal = parsed;
  serverHasSavedRow = true;
  serverUnreachableMessage = null;
  serverLoadedAt = Date.now();
  writeLocalCache(parsed);
  notifyListeners();
}

export function resetChartSettingsStateForTests() {
  cachedGlobal = null;
  serverLoadedAt = 0;
  serverUnreachableMessage = null;
  serverHasSavedRow = false;
  inFlightLoad = null;
  getSeq = 0;
  appliedGetSeq = 0;
  writeSeq = 0;
  lastSeenFetch = null;
  passiveDeskCache = null;
  passiveOptCache = null;
  passiveLastFetch = null;
}

export interface PassiveTradeMark {
  key: string;
  kind: "cost" | "buy" | "sell" | "opt";
  price: number;
  label: string;
}

let passiveDeskCache: { at: number; data: any; p?: Promise<any> } | null = null;
let passiveOptCache: { at: number; data: any; p?: Promise<any> } | null = null;
let passiveLastFetch: unknown = null;

function syncPassiveTestEnv() {
  const cur = (globalThis as { fetch?: unknown }).fetch ?? null;
  if (passiveLastFetch !== null && cur !== passiveLastFetch) {
    passiveDeskCache = null;
    passiveOptCache = null;
  }
  passiveLastFetch = cur;
}

export async function readCachedPassiveDesk(): Promise<any> {
  syncPassiveTestEnv();
  if (passiveDeskCache && Date.now() - passiveDeskCache.at < 15_000) {
    return passiveDeskCache.p ? passiveDeskCache.p : passiveDeskCache.data;
  }
  let p: Promise<any> | null = null;
  p = (async () => {
    try {
      const r = await get("/api/workspace");
      const d = errorOf(r) ? null : r.data;
      if (passiveDeskCache && passiveDeskCache.p === p) {
        passiveDeskCache = { at: Date.now(), data: d };
      }
      return d;
    } catch {
      return null;
    }
  })();
  passiveDeskCache = { at: Date.now(), data: null, p };
  return p;
}

export async function readCachedPassiveOptionBook(): Promise<any> {
  syncPassiveTestEnv();
  if (passiveOptCache && Date.now() - passiveOptCache.at < 15_000) {
    return passiveOptCache.p ? passiveOptCache.p : passiveOptCache.data;
  }
  let p: Promise<any> | null = null;
  p = (async () => {
    try {
      const r = await get("/api/options/book");
      const d = errorOf(r) ? null : r.data;
      if (passiveOptCache && passiveOptCache.p === p) {
        passiveOptCache = { at: Date.now(), data: d };
      }
      return d;
    } catch {
      return null;
    }
  })();
  passiveOptCache = { at: Date.now(), data: null, p };
  return p;
}

function fmtQty(n: number): string {
  return Number.isInteger(n) ? String(n) : n.toFixed(4).replace(/\.?0+$/, "");
}

function parseOptionPosition(raw: any, symUpper: string): { strike: number; right: "C" | "P"; qty: number; exp: string } | null {
  if (!raw || typeof raw !== "object") return null;
  const under = String(raw.underlying ?? raw.symbol ?? "").trim().toUpperCase();
  if (under && under !== symUpper) return null;
  const qty = Number(raw.contracts ?? raw.qty ?? raw.shares ?? 0);
  if (!Number.isFinite(qty) || Math.abs(qty) < 1e-9) return null;
  if (typeof raw.strike === "number" && Number.isFinite(raw.strike) && raw.strike > 0) {
    const r = String(raw.right ?? raw.put_call ?? "C").trim().toUpperCase();
    const right: "C" | "P" = r.startsWith("P") ? "P" : "C";
    const exp = String(raw.expiry ?? raw.exp ?? raw.expiration ?? "").trim() || "—";
    return { strike: raw.strike, right, qty, exp };
  }
  const words = String(raw.words ?? "").trim();
  const m = /^([A-Z0-9.-]+)\s+(.+?)\s+(\d+(?:\.\d+)?)\s+(CALL|PUT)$/i.exec(words);
  if (!m) return null;
  if (!under && m[1].toUpperCase() !== symUpper) return null;
  const strike = Number(m[3]);
  if (!Number.isFinite(strike) || strike <= 0) return null;
  const right: "C" | "P" = m[4].toUpperCase() === "PUT" ? "P" : "C";
  return { strike, right, qty, exp: m[2].trim() };
}

export function buildPassiveTradeMarks(opts: {
  symbol: string;
  trade: ChartTradeSettings;
  desk: any;
  optionBook: any;
  refPrice: number | null;
}): PassiveTradeMark[] {
  const sym = opts.symbol.trim().toUpperCase();
  if (!sym) return [];
  const out: PassiveTradeMark[] = [];
  const { trade, desk, optionBook, refPrice } = opts;

  if (trade.costBasisLine && desk && typeof desk === "object") {
    const activeMode = typeof desk.mode === "string" ? desk.mode : null;
    const books: any[] = Array.isArray(desk.books) ? desk.books : [];
    const orderedBooks = [
      ...books.filter((b) => b?.strategy === "me" && (!activeMode || b?.mode === activeMode)),
      ...books.filter((b) => b?.strategy === "me" && activeMode && b?.mode !== activeMode),
      ...books.filter((b) => b?.strategy !== "me" && (!activeMode || !b?.mode || b?.mode === activeMode)),
    ];
    let foundPos: any = null;
    for (const b of orderedBooks) {
      const p = (b?.positions ?? []).find(
        (x: any) => String(x?.symbol ?? "").toUpperCase() === sym && typeof x?.shares === "number" && Math.abs(x.shares) > 1e-9 && typeof x?.avg_price === "number" && x.avg_price > 0,
      );
      if (p) {
        foundPos = p;
        break;
      }
    }
    if (!foundPos && Array.isArray(desk.positions)) {
      foundPos = desk.positions.find(
        (x: any) => String(x?.symbol ?? "").toUpperCase() === sym && typeof x?.shares === "number" && Math.abs(x.shares) > 1e-9 && typeof x?.avg_price === "number" && x.avg_price > 0,
      );
    }
    if (foundPos) {
      const avg = Number(foundPos.avg_price);
      const sh = Number(foundPos.shares);
      const px = refPrice !== null && Number.isFinite(refPrice) && refPrice > 0 ? refPrice : typeof foundPos.last_close === "number" && foundPos.last_close > 0 ? foundPos.last_close : null;
      let pctWords = "■ 0.00%";
      if (px !== null && avg > 0) {
        const pct = ((px - avg) / avg) * 100 * (sh < 0 ? -1 : 1);
        const arrow = pct >= 0 ? "▲" : "▼";
        const sign = pct >= 0 ? "+" : "−";
        pctWords = `${arrow} ${sign}${Math.abs(pct).toFixed(2)}%`;
      }
      out.push({
        key: `cost-${sym}`,
        kind: "cost",
        price: avg,
        label: `AVG ${avg.toFixed(2)} · ${fmtQty(Math.abs(sh))} sh · ${pctWords}`,
      });
    }
  }

  if (trade.openOrderLines && desk && typeof desk === "object") {
    const activeMode = typeof desk.mode === "string" ? desk.mode : null;
    const books: any[] = Array.isArray(desk.books) ? desk.books : [];
    const seen = new Set<string>();
    const candidates: any[] = [];
    for (const b of books) {
      if (activeMode && b?.mode && b.mode !== activeMode) continue;
      for (const w of b?.working ?? []) candidates.push(w);
    }
    for (const o of desk.orders ?? []) {
      const st = String(o?.status ?? o?.state ?? "").toLowerCase();
      if (st === "working" || st === "sending" || st === "presubmitted" || st === "submitted") {
        candidates.push(o);
      }
    }
    for (const o of candidates) {
      if (String(o?.symbol ?? "").toUpperCase() !== sym) continue;
      const px = typeof o?.limit_price === "number" && o.limit_price > 0 ? o.limit_price : typeof o?.stop_price === "number" && o.stop_price > 0 ? o.stop_price : null;
      if (px === null) continue;
      const dedup = String(o?.order_ref ?? o?.id ?? `${o?.side}:${px}:${o?.shares}`);
      if (seen.has(dedup)) continue;
      seen.add(dedup);
      const isBuy = String(o?.side ?? "BUY").trim().toUpperCase().startsWith("B");
      const sideWord = isBuy ? "▲ BUY" : "▼ SELL";
      const qty = Number(o?.shares ?? o?.qty ?? 0);
      const ordType = String(o?.order_type ?? o?.type ?? "LMT").trim().toUpperCase();
      out.push({
        key: `ord-${dedup}`,
        kind: isBuy ? "buy" : "sell",
        price: px,
        label: `${sideWord} ${fmtQty(qty)} ${ordType} @ ${px.toFixed(2)}`,
      });
    }
  }

  if (trade.optionPositions && optionBook && typeof optionBook === "object") {
    const list: any[] = Array.isArray(optionBook.positions) ? optionBook.positions : [];
    list.forEach((raw, idx) => {
      const parsed = parseOptionPosition(raw, sym);
      if (!parsed) return;
      const strikeTxt = Number.isInteger(parsed.strike) ? String(parsed.strike) : String(parsed.strike);
      out.push({
        key: `opt-${raw.con_id ?? idx}-${strikeTxt}-${parsed.right}`,
        kind: "opt",
        price: parsed.strike,
        label: `OPT ${strikeTxt}${parsed.right} ×${fmtQty(parsed.qty)} · ${parsed.exp}`,
      });
    });
  }

  return out;
}
