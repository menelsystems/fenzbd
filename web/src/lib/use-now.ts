import { useEffect, useState } from "react";

/**
 * The current time, re-read every `intervalMs`, for relative times ("added 5 min ago") and
 * charts that move with the clock. Live updates only arrive when something changes, so the
 * time a query last updated is not "now".
 */
export function useNow(intervalMs: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => {
      setNow(Date.now());
    }, intervalMs);
    return () => {
      clearInterval(timer);
    };
  }, [intervalMs]);
  return now;
}
