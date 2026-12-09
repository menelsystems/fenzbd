import { useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import type { FormEvent } from "react";
import { useAddNzb } from "~/api/mutations";
import type { AddNzb } from "~/api/mutations";
import { catsQuery } from "~/api/queries";
import { Button } from "~/components/ui/Button";
import { Dialog } from "~/components/ui/Dialog";
import { SelectField, TextField } from "~/components/ui/fields";
import { inputClass } from "~/components/ui/styles";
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
  const pp = text("pp");
  return {
    cat: text("cat"),
    priority: Number(text("priority")),
    ...(pp === "" ? {} : { pp: Number(pp) }),
    nzbname: text("nzbname"),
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
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" form={formId} variant="primary" disabled={!ready || add.isPending}>
            {add.isPending ? "Adding…" : "Add"}
          </Button>
        </>
      }
    >
      <form id={formId} onSubmit={submit} className="flex flex-col gap-4">
        <div
          role="radiogroup"
          aria-label="Source"
          className="inline-flex w-fit rounded-md border border-line-strong p-0.5"
        >
          {(["file", "url"] as const).map((option) => (
            <label
              key={option}
              className={`cursor-pointer rounded px-3 py-1.5 text-[13px] has-focus-visible:outline-2 has-focus-visible:outline-primary ${source === option ? "bg-raised text-fg" : "text-muted"}`}
            >
              <input
                type="radio"
                name="source"
                value={option}
                checked={source === option}
                onChange={() => {
                  setSource(option);
                }}
                className="sr-only"
              />
              {option === "file" ? "File" : "URL"}
            </label>
          ))}
        </div>

        {source === "file" ? (
          <div className="flex flex-col gap-1.5">
            <label htmlFor={fileId} className="label">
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
              <ul className="mono flex flex-col gap-1 text-[12px] text-dim" aria-label="Selected files">
                {files.map((file) => (
                  <li key={`${file.name}-${file.size}-${file.lastModified}`} className="flex gap-3">
                    <span className="min-w-0 flex-1 truncate">{file.name}</span>
                    <span className="text-muted">{formatBytes(file.size)}</span>
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : (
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
        )}

        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <SelectField label="Category" name="cat" options={categoryOptions(cats.data ?? ["*"])} defaultValue="*" />
          <SelectField label="Priority" name="priority" options={[...PRIORITY_OPTIONS]} defaultValue="-100" />
          <SelectField label="Post-processing" name="pp" options={[...PP_OPTIONS]} defaultValue="" />
          <TextField label="Name" name="nzbname" autoComplete="off" />
          <TextField label="Password" name="password" type="password" autoComplete="off" />
        </div>
      </form>
    </Dialog>
  );
}
