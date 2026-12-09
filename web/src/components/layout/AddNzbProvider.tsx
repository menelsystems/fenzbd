import { useMemo, useState } from "react";
import type { DragEvent, ReactNode } from "react";
import { AddNzbContext } from "./add-context";
import { AddNzbDialog } from "./AddNzbDialog";

const hasFiles = (event: DragEvent) => event.dataTransfer.types.includes("Files");

function onDragOver(event: DragEvent): void {
  if (hasFiles(event)) {
    event.preventDefault();
  }
}

/** Holds the Add NZB dialog and accepts NZB files dropped anywhere on the page. */
export function AddNzbProvider({ children }: { children: ReactNode }) {
  const [dialog, setDialog] = useState<{ files: File[] } | null>(null);
  const [dragging, setDragging] = useState(false);
  const value = useMemo(
    () => ({
      openAdd: (files: File[] = []) => {
        setDialog({ files });
      },
    }),
    [],
  );

  const onDragEnter = (event: DragEvent) => {
    if (hasFiles(event)) {
      setDragging(true);
    }
  };
  const onDragLeave = () => {
    setDragging(false);
  };
  const onDrop = (event: DragEvent) => {
    setDragging(false);
    if (!hasFiles(event)) {
      return;
    }
    event.preventDefault();
    const files = [...event.dataTransfer.files];
    if (files.length > 0) {
      setDialog({ files });
    }
  };

  return (
    <AddNzbContext value={value}>
      <div onDragEnter={onDragEnter} onDragOver={onDragOver} className="min-h-dvh">
        {children}
      </div>
      {dragging ? (
        <div
          onDragOver={onDragOver}
          onDragLeave={onDragLeave}
          onDrop={onDrop}
          className="fixed inset-0 z-40 grid place-items-center bg-ground/80 p-6"
        >
          <div className="pointer-events-none rounded-xl border-2 border-dashed border-primary px-10 py-8 text-[15px] text-fg">
            Drop NZB
          </div>
        </div>
      ) : null}
      {dialog ? (
        <AddNzbDialog
          initialFiles={dialog.files}
          onClose={() => {
            setDialog(null);
          }}
        />
      ) : null}
    </AddNzbContext>
  );
}
