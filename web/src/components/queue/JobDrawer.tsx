import { useQuery } from "@tanstack/react-query";
import { filesQuery } from "~/api/queries";
import type { JobFile, QueueSlot } from "~/api/types";
import { ArticleDetails } from "~/components/articles/ArticleDetails";
import { Dialog } from "~/components/ui/Dialog";
import { ProgressBar } from "~/components/ui/ProgressBar";
import { Table, Td, Th } from "~/components/ui/Table";
import { categoryLabel } from "~/lib/format";

function fileProgress(file: JobFile): number {
  const total = Number(file.mb);
  return total > 0 ? (total - Number(file.mbleft)) / total : 1;
}

function FileTable({ nzoId }: { nzoId: string }) {
  const { data: files, isPending } = useQuery(filesQuery(nzoId));
  if (isPending) {
    return <p className="m-0 text-[13px] text-muted">Loading</p>;
  }
  if (!files || files.length === 0) {
    return <p className="m-0 text-[13px] text-muted">No files</p>;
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
          <tr key={file.nzf_id} className="group">
            <Td className="mono text-[12px] [overflow-wrap:anywhere] text-fg">{file.filename}</Td>
            <Td className="mono text-[12px]">{file.mb} MB</Td>
            <Td>
              <ProgressBar
                value={fileProgress(file)}
                label={`${file.filename} progress`}
                color="var(--color-primary)"
              />
            </Td>
            <Td className="text-[12px]">{file.set ? `${file.status} · ${file.set}` : file.status}</Td>
          </tr>
        ))}
      </tbody>
    </Table>
  );
}

export function JobDrawer({ slot, onClose }: { slot: QueueSlot; onClose: () => void }) {
  return (
    <Dialog title={slot.filename} drawer onClose={onClose}>
      <div className="flex flex-col gap-5">
        <p className="m-0 text-[12.5px] text-muted">
          {[categoryLabel(slot.cat), slot.size, `${slot.percentage}%`, slot.status].join(" · ")}
        </p>
        <ArticleDetails nzoId={slot.nzo_id} />
        <section aria-label="Files" className="flex flex-col gap-3">
          <h3 className="label m-0">Files</h3>
          <FileTable nzoId={slot.nzo_id} />
        </section>
      </div>
    </Dialog>
  );
}
