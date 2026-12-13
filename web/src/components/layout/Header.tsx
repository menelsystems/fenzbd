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

// Both icons stay mounted and cross-fade, so the swap animates both ways.
const ICON_SWAP = "grid transition-[opacity,scale,filter] duration-300 ease-[cubic-bezier(0.2,0,0,1)]";
const HIDDEN = "scale-25 opacity-0 blur-[4px]";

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
      <span className="relative grid size-3.5 place-items-center">
        <span className={`${ICON_SWAP} ${on ? "" : HIDDEN}`}>
          <SoundIcon />
        </span>
        <span className={`absolute inset-0 ${ICON_SWAP} ${on ? HIDDEN : ""}`}>
          <MuteIcon />
        </span>
      </span>
    </Button>
  );
}

export function Header() {
  const { openAdd } = useAddNzbDialog();
  return (
    <header className="border-b border-line-soft">
      <div className="mx-auto flex min-h-16 max-w-[1376px] flex-wrap items-center gap-x-8 gap-y-3 px-4 py-3 sm:px-8">
        <Link to="/" data-cuelume-tap="" className="flex items-center gap-2.5 text-fg" aria-label="fenzbd overview">
          <LogoIcon />
          <span className="mono text-title font-medium tracking-[-0.01em]">fenzbd</span>
        </Link>
        <nav aria-label="Main" className="flex flex-wrap gap-1 text-body">
          {NAV.map((item) => (
            <Link
              key={item.to}
              to={item.to}
              activeOptions={{ exact: item.exact }}
              data-cuelume-tap=""
              className="rounded-md px-3 py-2 text-muted transition-colors hover:text-fg"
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
