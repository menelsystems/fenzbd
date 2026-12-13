import { useQuery } from "@tanstack/react-query";
import { filesQuery } from "~/api/queries";
import type { JobFileItem, QueueJob } from "~/api/types";
import { ArticleDetails } from "~/components/articles/ArticleDetails";
import { Dialog } from "~/components/ui/Dialog";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { Table, Td, Th } from "~/components/ui/Table";
import { STATE_LABELS, jobProgress } from "./queue-model";
import { categoryLabel, formatBytes } from "~/lib/format";

function fileProgress(file: JobFileItem): number {
  return file.size_bytes > 0 ? 1 - file.remaining_bytes / file.size_bytes : 1;
}

function FileTable({ nzoId }: { nzoId: string }) {
  const { data: files, isPending } = useQuery(filesQuery(nzoId));
  if (isPending) {
    return <p className="m-0 text-body text-muted">Loading</p>;
  }
  if (!files || files.length === 0) {
    return <p className="m-0 text-body text-muted">Empty</p>;
  }
  return (
    <Table label="Files" minWidth={520}>
      <thead>
        <tr>
          <Th>File</Th>
          <Th className="w-24">Size</Th>
          <Th className="w-32">Done</Th>
          <Th className="w-20">State</Th>
        </tr>
      </thead>
      <tbody>
        {files.map((file) => (
          <tr key={file.id} className="group">
            <Td className="mono text-meta [overflow-wrap:anywhere] text-fg">{file.name}</Td>
            <Td className="mono text-meta">{formatBytes(file.size_bytes)}</Td>
            <Td>
              <ProgressBar value={fileProgress(file)} label={`${file.name} progress`} color="var(--color-primary)" />
            </Td>
            <Td className="text-meta">{file.par2_set ? `${file.state} · ${file.par2_set}` : file.state}</Td>
          </tr>
        ))}
      </tbody>
    </Table>
  );
}

export function JobDrawer({ slot, onClose }: { slot: QueueJob; onClose: () => void }) {
  return (
    <Dialog title={slot.name} drawer onClose={onClose}>
      <div className="flex flex-col gap-5">
        <p className="m-0 text-meta text-muted">
          {[
            categoryLabel(slot.category ?? ""),
            formatBytes(slot.size_bytes),
            `${Math.floor(jobProgress(slot) * 100)}%`,
            STATE_LABELS[slot.state],
          ].join(" · ")}
        </p>
        <ArticleDetails nzoId={slot.id} />
        <section aria-label="Files" className="flex flex-col gap-3">
          <h3 className="section-title m-0">Files</h3>
          <FileTable nzoId={slot.id} />
        </section>
      </div>
    </Dialog>
  );
}
