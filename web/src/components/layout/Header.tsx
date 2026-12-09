import { Link } from "@tanstack/react-router";
import { useAddNzbDialog } from "./add-context";
import { PauseControl } from "./PauseControl";
import { SpeedLimitControl } from "./SpeedLimitControl";
import { Button } from "~/components/ui/Button";
import { LogoIcon, PlusIcon } from "~/components/ui/icons";

const NAV = [
  { to: "/", label: "Overview", exact: true },
  { to: "/queue", label: "Queue", exact: false },
  { to: "/history", label: "History", exact: false },
  { to: "/servers", label: "Servers", exact: false },
  { to: "/config", label: "Config", exact: false },
] as const;

export function Header() {
  const { openAdd } = useAddNzbDialog();
  return (
    <header className="border-b border-line-soft">
      <div className="mx-auto flex min-h-16 max-w-[1376px] flex-wrap items-center gap-x-8 gap-y-3 px-4 py-3 sm:px-8">
        <Link to="/" className="flex items-center gap-2.5 text-fg" aria-label="fenzbd overview">
          <LogoIcon />
          <span className="mono text-[15px] font-medium tracking-[-0.01em]">fenzbd</span>
        </Link>
        <nav aria-label="Main" className="flex flex-wrap gap-1 text-[13.5px]">
          {NAV.map((item) => (
            <Link
              key={item.to}
              to={item.to}
              activeOptions={{ exact: item.exact }}
              className="rounded-md px-3 py-2 text-muted hover:text-fg"
              activeProps={{ className: "bg-raised text-fg", "aria-current": "page" }}
            >
              {item.label}
            </Link>
          ))}
        </nav>
        <div className="flex-1" />
        <div className="flex flex-wrap gap-2">
          <SpeedLimitControl />
          <PauseControl />
          <Button
            variant="primary"
            onClick={() => {
              openAdd();
            }}
          >
            <PlusIcon />
            Add NZB
          </Button>
        </div>
      </div>
    </header>
  );
}
