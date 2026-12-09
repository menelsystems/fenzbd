/** Per-article state bytes from `ArticleMap.states` (docs/design/dashboard-api.md). */
export const STATE_WAITING = 0;
export const STATE_IN_FLIGHT = 1;
export const STATE_MISSING = 2;
export const STATE_DONE_UNKNOWN = 3;
export const STATE_SERVER_BASE = 4;

export function decodeStates(base64: string): Uint8Array {
  const binary = atob(base64);
  const out = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    out[index] = binary.codePointAt(index) ?? 0;
  }
  return out;
}

export type GridLayout = { cell: number; gap: number; columns: number; rows: number; height: number };

/** Cell sizes from the design's 9px squares down to 2px for very large jobs. */
const SIZES = [
  { cell: 9, gap: 3 },
  { cell: 6, gap: 2 },
  { cell: 4, gap: 1 },
  { cell: 3, gap: 1 },
  { cell: 2, gap: 0 },
] as const;

const MAX_HEIGHT = 420;

/** Picks the largest cell size whose grid fits under `MAX_HEIGHT` for `count` articles. */
export function layoutGrid(count: number, width: number): GridLayout {
  let chosen: GridLayout | null = null;
  for (const size of SIZES) {
    const pitch = size.cell + size.gap;
    const columns = Math.max(1, Math.floor((width + size.gap) / pitch));
    const rows = Math.ceil(count / columns);
    const height = Math.max(0, rows * pitch - size.gap);
    chosen = { ...size, columns, rows, height };
    if (height <= MAX_HEIGHT) {
      return chosen;
    }
  }
  return chosen ?? { cell: 9, gap: 3, columns: 1, rows: count, height: count * 12 };
}

/** Article index under a point in CSS pixels, or null between cells / past the end. */
export function hitTest(layout: GridLayout, count: number, x: number, y: number): number | null {
  const pitch = layout.cell + layout.gap;
  const column = Math.floor(x / pitch);
  const row = Math.floor(y / pitch);
  if (
    column < 0 ||
    row < 0 ||
    column >= layout.columns ||
    x - column * pitch > layout.cell ||
    y - row * pitch > layout.cell
  ) {
    return null;
  }
  const index = row * layout.columns + column;
  return index < count ? index : null;
}

export type Palette = {
  waiting: string;
  inFlight: string;
  inFlightEdge: string;
  missing: string;
  doneUnknown: string;
  server: (index: number) => string;
};

function cellColor(state: number, palette: Palette): string {
  if (state === STATE_IN_FLIGHT) {
    return palette.inFlight;
  }
  if (state === STATE_MISSING) {
    return palette.missing;
  }
  if (state === STATE_DONE_UNKNOWN) {
    return palette.doneUnknown;
  }
  return state >= STATE_SERVER_BASE ? palette.server(state - STATE_SERVER_BASE) : palette.waiting;
}

/** Draws every article as one square; `ctx` is already scaled for devicePixelRatio. */
export function drawGrid(
  ctx: CanvasRenderingContext2D,
  states: Uint8Array,
  layout: GridLayout,
  palette: Palette,
): void {
  const { cell, gap, columns } = layout;
  const pitch = cell + gap;
  const outline = cell >= 4;
  ctx.lineWidth = 1.5;
  let current = "";
  for (let index = 0; index < states.length; index += 1) {
    const state = states[index] ?? STATE_WAITING;
    const x = (index % columns) * pitch;
    const y = Math.floor(index / columns) * pitch;
    if (state === STATE_MISSING && outline) {
      ctx.strokeStyle = palette.missing;
      ctx.strokeRect(x + 0.75, y + 0.75, cell - 1.5, cell - 1.5);
    } else {
      const color = cellColor(state, palette);
      // Only touch fillStyle when the colour changes: runs of one server are common.
      if (color !== current) {
        ctx.fillStyle = color;
        current = color;
      }
      ctx.fillRect(x, y, cell, cell);
      if (state === STATE_IN_FLIGHT && outline) {
        ctx.strokeStyle = palette.inFlightEdge;
        ctx.strokeRect(x + 0.5, y + 0.5, cell - 1, cell - 1);
      }
    }
  }
}

export function describeState(state: number, serverName: (index: number) => string): string {
  if (state === STATE_WAITING) {
    return "waiting";
  }
  if (state === STATE_IN_FLIGHT) {
    return "in flight";
  }
  if (state === STATE_MISSING) {
    return "missing";
  }
  if (state === STATE_DONE_UNKNOWN) {
    return "done";
  }
  return serverName(state - STATE_SERVER_BASE);
}
