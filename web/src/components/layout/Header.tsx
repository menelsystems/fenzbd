import { Link } from "@tanstack/react-router";
import { useAddNzbDialog } from "./add-context";
import { PauseControl } from "./PauseControl";
import { SpeedLimitControl } from "./SpeedLimitControl";
import { Button } from "~/components/ui/Button";
import { LogoIcon, MuteIcon, PlusIcon, SoundIcon } from "~/components/ui/icons";
import { setSoundEnabled, useSoundEnabled } from "~/lib/sound";

const NAV = [
  { to: "/", label: "Overview", exact: true },
  { to: "/queue", label: "Queue", exact: false },
  { to: "/history", label: "History", exact: false },
  { to: "/servers", label: "Servers", exact: false },
  { to: "/config", label: "Config", exact: false },
] as const;

function SoundToggle() {
  const on = useSoundEnabled();
  return (
    <Button
      variant="ghost"
      aria-label="Sound"
      aria-pressed={on}
      onClick={() => {
        void setSoundEnabled(!on);
      }}
    >
      {on ? <SoundIcon /> : <MuteIcon />}
    </Button>
  );
}

export function Header() {
  const { openAdd } = useAddNzbDialog();
  return (
    <header className="border-b border-line-soft">
      <div className="mx-auto flex min-h-16 max-w-[1376px] flex-wrap items-center gap-x-8 gap-y-3 px-4 py-3 sm:px-8">
        <Link
          to="/"
          data-cuelume-navigate=""
          className="flex items-center gap-2.5 text-fg"
          aria-label="fenzbd overview"
        >
          <LogoIcon />
          <span className="mono text-title font-medium tracking-[-0.01em]">fenzbd</span>
        </Link>
        <nav aria-label="Main" className="flex flex-wrap gap-1 text-body">
          {NAV.map((item) => (
            <Link
              key={item.to}
              to={item.to}
              activeOptions={{ exact: item.exact }}
              data-cuelume-navigate=""
              className="rounded-md px-3 py-2 text-muted hover:text-fg"
              activeProps={{ className: "bg-raised text-fg", "aria-current": "page" }}
            >
              {item.label}
            </Link>
          ))}
        </nav>
        <div className="flex-1" />
        <div className="flex flex-wrap gap-2">
          <SoundToggle />
          <SpeedLimitControl />
          <PauseControl />
          <Button
            variant="primary"
            cue="open"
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
