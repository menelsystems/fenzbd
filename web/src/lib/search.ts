/** Route search params (no schema library: two optional fields do not need one). */

export type ListSearch = { query?: string; page?: number; status?: string };

/** Keeps only the known, well-formed keys so URLs stay clean (`/queue`, not `/queue?query=&page=1`). */
export function validateListSearch(search: Record<string, unknown>): ListSearch {
  const out: ListSearch = {};
  const { query, page, status } = search;
  if (typeof query === "string" && query !== "") {
    out.query = query;
  }
  const pageNumber = Number(page);
  if (Number.isInteger(pageNumber) && pageNumber > 1) {
    out.page = pageNumber;
  }
  if (typeof status === "string" && status !== "") {
    out.status = status;
  }
  return out;
}

/** Builds the next search object, dropping empty values. */
export function nextSearch(values: { query: string; page: number; status?: string }): ListSearch {
  return validateListSearch(values);
}
