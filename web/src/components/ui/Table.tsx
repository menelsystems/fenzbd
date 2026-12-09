import type { ReactNode, TdHTMLAttributes, ThHTMLAttributes } from "react";

export function Table({ label, minWidth = 0, children }: { label: string; minWidth?: number; children: ReactNode }) {
  return (
    <div className="overflow-x-auto">
      <table aria-label={label} className="w-full border-separate border-spacing-0 text-[13px]" style={{ minWidth }}>
        {children}
      </table>
    </div>
  );
}

export function Th({ className = "", children, ...rest }: ThHTMLAttributes<HTMLTableCellElement>) {
  return (
    <th
      scope="col"
      className={`border-b border-line-strong pr-4 pb-2.5 text-left text-[11px] font-medium tracking-[.08em] text-muted uppercase ${className}`}
      {...rest}
    >
      {children}
    </th>
  );
}

export function Td({ className = "", children, ...rest }: TdHTMLAttributes<HTMLTableCellElement>) {
  return (
    <td
      className={`border-b border-line-soft py-3 pr-4 align-top text-dim group-last:border-b-0 group-hover:bg-row ${className}`}
      {...rest}
    >
      {children}
    </td>
  );
}
