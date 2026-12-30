import { LAYOUT_VERSION, syncArea, type AreaLink, type LayoutDoc } from "./layouts";

export type ChartGridId = "1" | "2v" | "2h" | "3" | "4" | "6" | "8" | "16";

export const CHART_GRID_PRESETS: [ChartGridId, string, number, number][] = [
  ["1", "1 chart", 1, 1],
  ["2v", "2 side by side", 2, 1],
  ["2h", "2 stacked", 1, 2],
  ["3", "3 charts", 3, 1],
  ["4", "4 charts", 2, 2],
  ["6", "6 charts", 3, 2],
  ["8", "8 charts", 4, 2],
  ["16", "16 charts", 4, 4],
];

const IND_LINKS: AreaLink[] = ["1", "2", "3", "4", "5", "6", "none"];

export function gridLinkForIndex(idx: number, sync: boolean): AreaLink {
  if (sync) return "1";
  return IND_LINKS[idx % IND_LINKS.length];
}

export function buildChartGridDoc(id: ChartGridId, sync: boolean): LayoutDoc {
  const preset = CHART_GRID_PRESETS.find(([k]) => k === id) ?? CHART_GRID_PRESETS[0];
  const [, label, colsN, rowsN] = preset;
  const cols = Array.from({ length: colsN }, () => "1fr");
  const rows = Array.from({ length: rowsN }, () => "1fr");
  const areas = [];
  let idx = 0;
  for (let r = 1; r <= rowsN; r++) {
    for (let c = 1; c <= colsN; c++) {
      const link = gridLinkForIndex(idx, sync);
      areas.push(
        syncArea({
          id: `a${idx + 1}`,
          col: c,
          row: r,
          colSpan: 1,
          rowSpan: 1,
          tabs: [{ id: "t1", panel: "chart", link, state: {} }],
          active: 0,
        }),
      );
      idx++;
    }
  }
  return {
    version: LAYOUT_VERSION,
    description: `${label}${sync ? " (synced)" : ""}`,
    cols,
    rows,
    areas,
  };
}

export function detectChartGrid(doc: LayoutDoc): ChartGridId | null {
  if (!doc.areas.length || !doc.areas.every((a) => a.panel === "chart" && a.colSpan === 1 && a.rowSpan === 1)) {
    return null;
  }
  for (const [id, , colsN, rowsN] of CHART_GRID_PRESETS) {
    if (doc.cols.length === colsN && doc.rows.length === rowsN && doc.areas.length === colsN * rowsN) {
      return id;
    }
  }
  return null;
}
