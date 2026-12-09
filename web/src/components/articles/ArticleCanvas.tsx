import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { KeyboardEvent, PointerEvent } from "react";
import { aggregateStates, decodeStates, describeState, drawGrid, hitTest, layoutGrid } from "./article-grid";
import type { GridLayout, Palette } from "./article-grid";
import type { ArticleMap } from "~/api/types";
import { IN_FLIGHT_FILL, MISSING_COLOR, UNKNOWN_DONE_FILL, WAITING_FILL } from "~/lib/colors";
import type { ColorOf } from "~/lib/colors";
import { useDevicePixelRatio } from "~/lib/device-pixel-ratio";
import { formatCount } from "~/lib/format";

/** Tooltip placement next to the inspected square (px). */
const TOOLTIP_OFFSET = 7;
const TOOLTIP_WIDTH = 200;

type ArticleCanvasProps = { map: ArticleMap; colorOf: ColorOf };

const KEY_STEPS: Partial<Record<string, "left" | "right" | "up" | "down" | "home" | "end">> = {
  ArrowLeft: "left",
  ArrowRight: "right",
  ArrowUp: "up",
  ArrowDown: "down",
  Home: "home",
  End: "end",
};

function moveCursor(cell: number, key: string, layout: GridLayout, cells: number): number | null {
  const step = KEY_STEPS[key];
  if (step === undefined) {
    return null;
  }
  const delta = { left: -1, right: 1, up: -layout.columns, down: layout.columns, home: -cell, end: cells } as const;
  return Math.min(cells - 1, Math.max(0, cell + delta[step]));
}

function cellOrigin(cell: number, layout: GridLayout) {
  const pitch = layout.cell + layout.gap;
  return { x: (cell % layout.columns) * pitch, y: Math.floor(cell / layout.columns) * pitch };
}

/**
 * Every article of a job as one square on a single canvas (100k squares draw in a few ms;
 * the same as DOM nodes would not). Pointer, touch and the arrow keys inspect a square; the
 * legend next to it is the text summary.
 */
export function ArticleCanvas({ map, colorOf }: ArticleCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [width, setWidth] = useState(0);
  const [pointer, setPointer] = useState<number | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);
  const ratio = useDevicePixelRatio();

  const measure = useCallback((node: HTMLDivElement | null) => {
    if (!node) {
      return;
    }
    setWidth(node.clientWidth);
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver((entries) => {
      setWidth(Math.floor(entries[0]?.contentRect.width ?? node.clientWidth));
    });
    observer.observe(node);
    return () => {
      observer.disconnect();
    };
  }, []);

  const states = useMemo(() => decodeStates(map.states), [map.states]);
  // Stable between hovers so moving the pointer does not repaint 100k squares.
  const layout = useMemo(() => layoutGrid(states.length, width), [states.length, width]);
  const cells = useMemo(() => aggregateStates(states, layout.per), [states, layout.per]);
  const palette = useMemo<Palette>(() => {
    const ids = map.servers.map((server) => server.id);
    return {
      waiting: WAITING_FILL,
      inFlight: IN_FLIGHT_FILL,
      inFlightEdge: colorOf(ids[0] ?? "", 0),
      missing: MISSING_COLOR,
      doneUnknown: UNKNOWN_DONE_FILL,
      server: (index) => colorOf(ids[index] ?? "", index),
    };
  }, [map.servers, colorOf]);

  // Imperative canvas painting: the one effect here syncs pixels to props, it fetches nothing.
  useEffect(() => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx || width === 0) {
      return;
    }
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(layout.height * ratio);
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, layout.height);
    drawGrid(ctx, cells, layout, palette);
  }, [cells, layout, palette, width, ratio]);

  const onPointer = (event: PointerEvent<HTMLCanvasElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    setPointer(hitTest(layout, cells.length, event.clientX - rect.left, event.clientY - rect.top));
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      setCursor(null);
      return;
    }
    const next = moveCursor(cursor ?? 0, event.key, layout, cells.length);
    if (next !== null) {
      event.preventDefault();
      setCursor(next);
    }
  };

  const active = pointer ?? cursor;
  const serverName = (index: number) => map.servers[index]?.display_name ?? `server ${index + 1}`;
  const first = active === null ? 0 : active * layout.per + 1;
  const last = active === null ? 0 : Math.min(states.length, (active + 1) * layout.per);
  const label =
    active === null
      ? ""
      : `#${formatCount(first)}${last > first ? `–${formatCount(last)}` : ""} · ${describeState(cells[active] ?? 0, serverName)}`;
  const origin = active === null ? null : cellOrigin(active, layout);

  return (
    <div ref={measure} className="relative w-full">
      {/* Keyboard access: a native range over square positions; Up/Down move a row. */}
      <input
        type="range"
        aria-label={`${formatCount(states.length)} articles`}
        aria-valuetext={label || undefined}
        min={1}
        max={Math.max(1, cells.length)}
        value={(cursor ?? 0) + 1}
        onChange={(event) => {
          setCursor(Number(event.currentTarget.value) - 1);
        }}
        onKeyDown={onKeyDown}
        onFocus={() => {
          setCursor((value) => value ?? 0);
        }}
        onBlur={() => {
          setCursor(null);
        }}
        className="peer sr-only"
      />
      <canvas
        ref={canvasRef}
        aria-hidden="true"
        onPointerMove={onPointer}
        onPointerDown={onPointer}
        onPointerLeave={(event) => {
          if (event.pointerType === "mouse") {
            setPointer(null);
          }
        }}
        className="block touch-pan-y rounded-sm peer-focus-visible:outline-2 peer-focus-visible:outline-offset-4 peer-focus-visible:outline-primary"
        style={{ width, height: layout.height }}
      />
      {origin ? (
        <>
          <div
            aria-hidden="true"
            className="pointer-events-none absolute rounded-[1px] outline-2 outline-fg"
            style={{ left: origin.x, top: origin.y, width: layout.cell, height: layout.cell }}
          />
          <div
            aria-hidden="true"
            className="mono pointer-events-none absolute z-10 rounded border border-line-strong bg-raised px-2 py-1 text-[11.5px] whitespace-nowrap text-fg shadow-lg shadow-black/40"
            style={{
              left: Math.min(origin.x + TOOLTIP_OFFSET * 2, Math.max(0, width - TOOLTIP_WIDTH)),
              top: origin.y + layout.cell + TOOLTIP_OFFSET,
            }}
          >
            {label}
          </div>
        </>
      ) : null}
    </div>
  );
}
