/** Route search params (no schema library: two optional fields do not need one). */

export type ListSearch = { q?: string; page?: number; status?: string };

/** Keeps only the known, well-formed keys so URLs stay clean (`/queue`, not `/queue?q=&page=1`). */
export function validateListSearch(search: Record<string, unknown>): ListSearch {
  const out: ListSearch = {};
  const { q, page, status } = search;
  if (typeof q === "string" && q !== "") {
    out.q = q;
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
export function nextSearch(values: { q: string; page: number; status?: string }): ListSearch {
  return validateListSearch(values);
}
