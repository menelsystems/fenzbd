import { createContext, use } from "react";

export type AddNzbContextValue = { openAdd: (files?: File[]) => void };

export const AddNzbContext = createContext<AddNzbContextValue>({
  openAdd: () => {
    // No provider: adding is unavailable (tests, isolated stories).
  },
});

export function useAddNzbDialog(): AddNzbContextValue {
  return use(AddNzbContext);
}
