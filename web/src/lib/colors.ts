/** One colour per server index; the first two match the design's primary and backup. */
export const SERVER_COLORS = [
  "#5EA3F7",
  "#E9A23B",
  "#7CCB8F",
  "#C792EA",
  "#5FD0C7",
  "#F28FB8",
  "#D7C46B",
  "#9AA7F5",
] as const;

export const MISSING_COLOR = "#F2705E";
export const IN_FLIGHT_FILL = "#2B4A6E";
export const WAITING_FILL = "#22272C";
export const UNKNOWN_DONE_FILL = "#5C6670";
export const IDLE_KEY = "#3A4148";

export function serverColor(index: number): string {
  return SERVER_COLORS[index % SERVER_COLORS.length] ?? SERVER_COLORS[0];
}

export type ColorOf = (id: string, fallbackIndex: number) => string;

const colorCache = new Map<string, ColorOf>();

/**
 * Colours servers by their position in `servers` so every panel agrees. The function is
 * cached per server list, so it keeps its identity across polls (no canvas repaint).
 */
export function colorsFor(servers: readonly { id: string }[]): ColorOf {
  const signature = servers.map((server) => server.id).join("\u0000");
  const cached = colorCache.get(signature);
  if (cached) {
    return cached;
  }
  const index = new Map(servers.map((server, position) => [server.id, position]));
  const colorOf: ColorOf = (id, fallbackIndex) => serverColor(index.get(id) ?? fallbackIndex);
  colorCache.set(signature, colorOf);
  return colorOf;
}
