import type { ArticleMap } from "~/api/types";

const ARCHIVE_LABEL = { rar: "RAR", "7z": "7z", zip: "ZIP" } as const;

export function thenSteps(next: ArticleMap["next"]): string[] {
  const steps: string[] = [];
  if (next.archive) {
    const volumes = next.archive_volumes > 1 ? ` (${next.archive_volumes} volumes)` : "";
    steps.push(`unpack ${ARCHIVE_LABEL[next.archive]}${volumes}`);
  }
  if (next.sort_target) {
    steps.push(next.sort_target);
  }
  if (next.script) {
    steps.push(next.script);
  }
  return steps;
}
