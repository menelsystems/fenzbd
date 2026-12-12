/** Per-article state bytes from `ArticleMap.states` (described in web/openapi.json). */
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

/** `per` articles share one square once even 2px squares would exceed the height cap. */
export type GridLayout = { cell: number; gap: number; columns: number; rows: number; height: number; per: number };

/** Cell sizes from the design's 9px squares down to 2px for very large jobs. */
const SIZES = [
  { cell: 9, gap: 3 },
  { cell: 6, gap: 2 },
  { cell: 4, gap: 1 },
  { cell: 3, gap: 1 },
  { cell: 2, gap: 0 },
] as const;

export const MAX_HEIGHT = 420;
/** Squares this small are filled, not outlined. */
const MIN_OUTLINED_CELL = 4;
const OUTLINE_WIDTH = 1.5;
const EDGE_WIDTH = 1;

type Size = { cell: number; gap: number };

function fit(count: number, width: number, { cell, gap }: Size, per: number): GridLayout {
  const pitch = cell + gap;
  const columns = Math.max(1, Math.floor((width + gap) / pitch));
  const rows = Math.ceil(Math.ceil(count / per) / columns);
  return { cell, gap, columns, rows, height: Math.max(0, rows * pitch - gap), per };
}

/**
 * Picks the largest square whose grid fits under `MAX_HEIGHT`; when even 2px squares do not
 * fit (narrow screens, huge jobs), each square stands for `per` consecutive articles.
 */
export function layoutGrid(count: number, width: number): GridLayout {
  for (const size of SIZES) {
    const layout = fit(count, width, size, 1);
    if (layout.height <= MAX_HEIGHT) {
      return layout;
    }
  }
  const smallest = SIZES.at(-1) ?? SIZES[0];
  const { columns } = fit(count, width, smallest, 1);
  const capacity = Math.max(1, columns * Math.floor(MAX_HEIGHT / (smallest.cell + smallest.gap)));
  const per = Math.max(1, Math.ceil(count / capacity));
  return fit(count, width, smallest, per);
}

/** Rank used when several articles share a square: the most telling state wins. */
const RANK_ORDER = [STATE_WAITING, STATE_DONE_UNKNOWN, STATE_IN_FLIGHT, STATE_MISSING] as const;

function rank(state: number): number {
  // Server-delivered states (4 + idx) rank with "done".
  const known = (RANK_ORDER as readonly number[]).indexOf(state);
  return known === -1 ? RANK_ORDER.indexOf(STATE_DONE_UNKNOWN) : known;
}

/** One state per square: missing beats in flight beats done beats waiting. */
export function aggregateStates(states: Uint8Array, per: number): Uint8Array {
  if (per <= 1) {
    return states;
  }
  const out = new Uint8Array(Math.ceil(states.length / per));
  for (let cell = 0; cell < out.length; cell += 1) {
    let best = states[cell * per] ?? STATE_WAITING;
    const end = Math.min(states.length, (cell + 1) * per);
    for (let index = cell * per + 1; index < end; index += 1) {
      const state = states[index] ?? STATE_WAITING;
      if (rank(state) > rank(best)) {
        best = state;
      }
    }
    out[cell] = best;
  }
  return out;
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
  const outline = cell >= MIN_OUTLINED_CELL;
  ctx.lineWidth = OUTLINE_WIDTH;
  let current = "";
  for (let index = 0; index < states.length; index += 1) {
    const state = states[index] ?? STATE_WAITING;
    const x = (index % columns) * pitch;
    const y = Math.floor(index / columns) * pitch;
    if (state === STATE_MISSING && outline) {
      ctx.strokeStyle = palette.missing;
      ctx.strokeRect(x + OUTLINE_WIDTH / 2, y + OUTLINE_WIDTH / 2, cell - OUTLINE_WIDTH, cell - OUTLINE_WIDTH);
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
        ctx.strokeRect(x + EDGE_WIDTH / 2, y + EDGE_WIDTH / 2, cell - EDGE_WIDTH, cell - EDGE_WIDTH);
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
