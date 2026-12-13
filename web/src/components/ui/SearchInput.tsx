import { Input } from "@base-ui/react/input";
import { useRef, useState } from "react";
import { inputClass } from "./styles";

const DEBOUNCE_MS = 250;

type SearchInputProps = { label: string; value: string; onSearch: (value: string) => void };

/** Search box that reports what was typed once typing pauses for 250 ms. */
export function SearchInput({ label, value, onSearch }: SearchInputProps) {
  const [text, setText] = useState(value);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  return (
    <Input
      type="search"
      aria-label={label}
      placeholder="Search"
      data-cuelume-type=""
      value={text}
      onChange={(event) => {
        const next = event.currentTarget.value;
        setText(next);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => {
          onSearch(next);
        }, DEBOUNCE_MS);
      }}
      className={`${inputClass} sm:w-64`}
    />
  );
}
