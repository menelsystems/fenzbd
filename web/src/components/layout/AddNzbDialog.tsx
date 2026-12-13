import { Tabs } from "@base-ui/react/tabs";
import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import type { FormEvent } from "react";
import { useAddNzb } from "~/api/mutations";
import type { AddNzb } from "~/api/mutations";
import { catsQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { Dialog } from "~/components/ui/Dialog";
import { SelectField, TextField } from "~/components/ui/fields";
import { inputClass, labelClass } from "~/components/ui/styles";
import { formatBytes } from "~/lib/format";
import { PP_OPTIONS, PRIORITY_OPTIONS, categoryOptions } from "~/lib/options";

type Source = "file" | "url";

const NZB_ACCEPT = ".nzb,.gz,.bz2,.zip,.rar,.7z";

function readForm(form: HTMLFormElement): Omit<AddNzb, "files" | "url"> {
  const data = new FormData(form);
  const text = (name: string) => {
    const value = data.get(name);
    return typeof value === "string" ? value : "";
  };
  const priority = PRIORITY_OPTIONS.find((option) => option.value === text("priority"))?.value;
  const pp = PP_OPTIONS.find((option) => option.value === text("pp"))?.value;
  return {
    category: text("cat"),
    ...(priority ? { priority } : {}),
    ...(pp ? { postProcessing: pp } : {}),
    name: text("nzbname"),
    password: text("password"),
  };
}

export function AddNzbDialog({ initialFiles, onClose }: { initialFiles: File[]; onClose: () => void }) {
  const [source, setSource] = useState<Source>("file");
  const [files, setFiles] = useState<File[]>(initialFiles);
  const [url, setUrl] = useState("");
  const cats = useQuery(catsQuery);
  const add = useAddNzb();
  const fileId = useId();
  const formId = useId();

  const ready = source === "file" ? files.length > 0 : /^https?:\/\//iu.test(url.trim());

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const options = readForm(event.currentTarget);
    const request: AddNzb = source === "file" ? { ...options, files } : { ...options, url: url.trim() };
    add.mutate(request, { onSuccess: onClose });
  };

  return (
    <Dialog
      title="Add NZB"
      onClose={onClose}
      footer={
        <>
          <Button cue="close" onClick={onClose}>
            Cancel
          </Button>
          <Button type="submit" form={formId} variant="primary" disabled={!ready || add.isPending}>
            {add.isPending ? "Adding…" : "Add"}
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit} className="flex flex-col gap-4">
        <Tabs.Root
          value={source}
          onValueChange={(next: Source) => {
            setSource(next);
          }}
          className="flex flex-col gap-4"
        >
          <Tabs.List aria-label="Source" className="inline-flex w-fit rounded-md border border-line-strong p-0.5">
            {(["file", "url"] as const).map((option) => (
              <Tabs.Tab
                key={option}
                value={option}
                data-cuelume-select=""
                className="cursor-pointer rounded px-3 py-1.5 text-body text-muted hover:text-fg data-active:bg-raised data-active:text-fg"
              >
                {option === "file" ? "File" : "URL"}
              </Tabs.Tab>
            ))}
          </Tabs.List>
          <Tabs.Panel value="file" className="flex flex-col gap-1.5">
            <label htmlFor={fileId} className={labelClass}>
              NZB files
            </label>
            <input
              id={fileId}
              type="file"
              multiple
              accept={NZB_ACCEPT}
              onChange={(event) => {
                setFiles([...(event.currentTarget.files ?? [])]);
              }}
              className={`${inputClass} py-1.5 file:mr-3 file:rounded file:border-0 file:bg-raised file:px-2 file:text-fg`}
            />
            {files.length > 0 ? (
              <ul className="mono flex flex-col gap-1 text-meta text-dim" aria-label="Selected files">
                {files.map((file) => (
                  <li key={`${file.name}-${file.size}-${file.lastModified}`} className="flex gap-3">
                    <span className="min-w-0 flex-1 truncate">{file.name}</span>
                    <span className="text-muted">{formatBytes(file.size)}</span>
                  </li>
                ))}
              </ul>
            ) : null}
          </Tabs.Panel>
          <Tabs.Panel value="url">
            <TextField
              label="URL"
              type="url"
              value={url}
              onChange={(event) => {
                setUrl(event.currentTarget.value);
              }}
              placeholder="https://"
              autoComplete="off"
            />
          </Tabs.Panel>
        </Tabs.Root>

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <SelectField label="Category" name="cat" options={categoryOptions(cats.data ?? ["*"])} defaultValue="*" />
          <SelectField label="Priority" name="priority" options={[...PRIORITY_OPTIONS]} defaultValue="" />
          <SelectField label="Post-processing" name="pp" options={[...PP_OPTIONS]} defaultValue="" />
          <TextField label="Name" name="nzbname" autoComplete="off" />
          <TextField label="Password" name="password" type="password" autoComplete="off" />
        </div>
      </form>
    </Dialog>
  );
}
