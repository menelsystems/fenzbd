import { Button } from "~/components/ui/Button";
import { useAddNzbDialog } from "~/components/layout/add-context";
import type { CurrentJob as CurrentJobData } from "~/api/types";
import { ArticleDetails } from "~/components/articles/ArticleDetails";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { categoryLabel, formatAgo, formatBytes, formatCount } from "~/lib/format";

type CurrentJobProps = {
  job: CurrentJobData | null;
  /** Fallback progress (0..1) when the job has no article counts. */
  progress: number | null;
  now: number;
};

function subtitle(job: CurrentJobData, now: number): string {
  const parts = [categoryLabel(job.category), formatBytes(job.size_bytes)];
  if (job.article_count > 0) {
    parts.push(`${formatCount(job.article_count)} articles across ${formatCount(job.file_count)} files`);
  }
  parts.push(`added ${formatAgo(job.added_at, now)}`);
  return parts.join(" · ");
}

export function CurrentJob({ job, progress, now }: CurrentJobProps) {
  const { openAdd } = useAddNzbDialog();
  if (!job) {
    return (
      <section aria-labelledby="h-job" className="panel flex min-w-0 flex-[999_1_560px] flex-col gap-2 p-5">
        <h2 id="h-job" className="section-title m-0">
          Current job
        </h2>
        <div className="flex items-center gap-3">
          <p className="m-0 text-body text-muted">Empty</p>
          <Button size="sm" cue="open" onClick={() => openAdd()}>
            Add NZB
          </Button>
        </div>
      </section>
    );
  }
  const hasArticles = job.article_count > 0;
  const fraction = hasArticles ? job.articles_done / job.article_count : (progress ?? 0);
  return (
    <section aria-labelledby="h-job" className="panel flex min-w-0 flex-[999_1_560px] flex-col gap-4.5 p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-1">
          <span className="section-title">Current job</span>
          <h2 id="h-job" className="mono m-0 text-title font-medium [overflow-wrap:anywhere]">
            {job.name}
          </h2>
          <span className="text-meta text-muted">{subtitle(job, now)}</span>
        </div>
        <div className="mono flex flex-col gap-0.5 text-right">
          <span className="text-stat">{Math.floor(fraction * 100)}%</span>
          {hasArticles ? (
            <span className="text-meta text-muted">
              {formatCount(job.articles_done)} / {formatCount(job.article_count)}
            </span>
          ) : null}
        </div>
      </div>
      {hasArticles ? (
        <ArticleDetails nzoId={job.id} />
      ) : (
        <ProgressBar value={fraction} label={`${job.name} progress`} color="var(--color-primary)" />
      )}
    </section>
  );
}
