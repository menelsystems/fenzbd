import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { MouseEvent } from "react";
import { decodeStates, describeState, drawGrid, hitTest, layoutGrid } from "./article-grid";
import type { Palette } from "./article-grid";
import type { ArticleMap } from "~/api/types";
import { IN_FLIGHT_FILL, MISSING_COLOR, UNKNOWN_DONE_FILL, WAITING_FILL } from "~/lib/colors";
import type { ColorOf } from "~/lib/colors";
import { formatCount } from "~/lib/format";

type Hover = { index: number; x: number; y: number };

type ArticleCanvasProps = { map: ArticleMap; colorOf: ColorOf };

/**
 * Every article of a job as one square on a single canvas (100k squares draw in a few ms;
 * the same as DOM nodes would not). The accessible summary lives in the legend next to it.
 */
export function ArticleCanvas({ map, colorOf }: ArticleCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const [width, setWidth] = useState(0);
  const [hover, setHover] = useState<Hover | null>(null);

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
    const ratio = globalThis.devicePixelRatio || 1;
    canvas.width = Math.round(width * ratio);
    canvas.height = Math.round(layout.height * ratio);
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, layout.height);
    drawGrid(ctx, states, layout, palette);
  }, [states, layout, palette, width]);

  const onMove = (event: MouseEvent<HTMLCanvasElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    const x = event.clientX - rect.left;
    const y = event.clientY - rect.top;
    const index = hitTest(layout, states.length, x, y);
    setHover(index === null ? null : { index, x, y });
  };

  const serverName = (index: number) => map.servers[index]?.display_name ?? `server ${index + 1}`;
  const hoverState = hover ? (states[hover.index] ?? 0) : 0;

  return (
    <div ref={measure} className="relative w-full">
      <canvas
        ref={canvasRef}
        aria-hidden="true"
        onMouseMove={onMove}
        onMouseLeave={() => {
          setHover(null);
        }}
        className="block"
        style={{ width, height: layout.height }}
      />
      {hover ? (
        <div
          className="mono pointer-events-none absolute z-10 rounded border border-line-strong bg-raised px-2 py-1 text-[11.5px] whitespace-nowrap text-fg shadow-lg shadow-black/40"
          style={{ left: Math.min(hover.x + 12, Math.max(0, width - 180)), top: hover.y + 14 }}
        >
          #{formatCount(hover.index + 1)} · {describeState(hoverState, serverName)}
        </div>
      ) : null}
    </div>
  );
}
