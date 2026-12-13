import type { ReactNode } from "react";

type IconProps = { size?: number };

function Svg({ size = 14, children }: IconProps & { children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 14 14"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

export function PlusIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M7 2v10M2 7h10" />
    </Svg>
  );
}

export function PauseIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M4.5 2.5v9M9.5 2.5v9" />
    </Svg>
  );
}

export function PlayIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M4 2.5v9l7-4.5z" />
    </Svg>
  );
}

export function GaugeIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M2 10a5 5 0 1 1 10 0M7 10l2.5-3" />
    </Svg>
  );
}

export function GripIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M5 3h.01M9 3h.01M5 7h.01M9 7h.01M5 11h.01M9 11h.01" strokeWidth="2.2" />
    </Svg>
  );
}

export function MoreIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M3 7h.01M7 7h.01M11 7h.01" strokeWidth="2.4" />
    </Svg>
  );
}

export function CloseIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M3 3l8 8M11 3l-8 8" />
    </Svg>
  );
}

export function ChevronIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M4 5.5l3 3 3-3" />
    </Svg>
  );
}

export function CheckIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M3 7.5l2.5 2.5L11 4.5" />
    </Svg>
  );
}

export function TrashIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M2.5 4h9M5.5 4V2.5h3V4M3.5 4l.6 7.5h5.8l.6-7.5" />
    </Svg>
  );
}

export function SoundIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M2 5.5h2l3-2.5v8l-3-2.5H2z" />
      <path d="M9.5 5a2.5 2.5 0 010 4M11 3.5a4.5 4.5 0 010 7" />
    </Svg>
  );
}

export function MuteIcon({ size = 14 }: IconProps) {
  return (
    <Svg size={size}>
      <path d="M2 5.5h2l3-2.5v8l-3-2.5H2z" />
      <path d="M9.5 5.5l3 3M12.5 5.5l-3 3" />
    </Svg>
  );
}

export function LogoIcon() {
  return (
    <svg width="22" height="22" viewBox="0 0 22 22" fill="none" aria-hidden="true" focusable="false">
      <rect x="1" y="1" width="20" height="20" rx="5" stroke="currentColor" strokeWidth="1.5" />
      <path d="M7 8h8M7 11h5M7 14h8" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}
