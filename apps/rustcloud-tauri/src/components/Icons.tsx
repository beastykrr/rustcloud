import type { CSSProperties } from 'react';

export interface IconProps {
  size?: number;
  className?: string;
  style?: CSSProperties;
}

const base = (size: number, className?: string, style?: CSSProperties) => ({
  width: size,
  height: size,
  viewBox: '0 0 24 24',
  fill: 'none',
  stroke: 'currentColor',
  strokeWidth: 2,
  strokeLinecap: 'round' as const,
  strokeLinejoin: 'round' as const,
  className,
  style,
  'aria-hidden': true,
  focusable: false as const,
});

export function LogoIcon({ size = 18, className, style }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" className={className} style={style} aria-hidden focusable={false}>
      <path
        d="M2.5 14.5c2.2 0 2.6-6 5-6s2.7 8.5 5.2 8.5 2.5-7 5-7 2.3 4.5 4.3 4.5"
        stroke="currentColor"
        strokeWidth={2.4}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <path
        d="M3.5 19.5h17"
        stroke="currentColor"
        strokeWidth={1.6}
        strokeLinecap="round"
        opacity={0.55}
      />
    </svg>
  );
}

export function SearchIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <circle cx="11" cy="11" r="7" />
      <path d="M20 20l-3.6-3.6" />
    </svg>
  );
}

export function XIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  );
}

export function SlidersIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 18, props.className, props.style)}>
      <path d="M4 7h10M18 7h2M4 17h2M10 17h10" />
      <circle cx="16" cy="7" r="2" />
      <circle cx="8" cy="17" r="2" />
      <path d="M4 12h4M12 12h8" />
      <circle cx="10" cy="12" r="2" />
    </svg>
  );
}

export function QueueIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 18, props.className, props.style)}>
      <path d="M4 6h16M4 12h16M4 18h10" />
      <path d="M17 15v6l5-3z" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function PlayIcon(props: IconProps) {
  const size = props.size ?? 16;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      className={props.className}
      style={props.style}
      aria-hidden
      focusable={false}
    >
      <path d="M7 4.5v15l13-7.5z" />
    </svg>
  );
}

export function PauseIcon(props: IconProps) {
  const size = props.size ?? 16;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      className={props.className}
      style={props.style}
      aria-hidden
      focusable={false}
    >
      <rect x="6" y="4.5" width="4.2" height="15" rx="1" />
      <rect x="13.8" y="4.5" width="4.2" height="15" rx="1" />
    </svg>
  );
}

export function PrevIcon(props: IconProps) {
  const size = props.size ?? 18;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      className={props.className}
      style={props.style}
      aria-hidden
      focusable={false}
    >
      <path d="M19 5.5v13L9 12zM6 5.5h2.4v13H6z" />
    </svg>
  );
}

export function NextIcon(props: IconProps) {
  const size = props.size ?? 18;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="currentColor"
      className={props.className}
      style={props.style}
      aria-hidden
      focusable={false}
    >
      <path d="M5 5.5v13L15 12zM15.6 5.5H18v13h-2.4z" />
    </svg>
  );
}

export function ShuffleIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 18, props.className, props.style)}>
      <path d="M3 7h3.5c4.5 0 6.5 10 11 10H21" />
      <path d="M18 14l3 3-3 3" />
      <path d="M3 17h3.5c1.5 0 2.7-1.1 3.8-2.7M13.7 9.7C14.8 8.1 16 7 17.5 7H21" />
      <path d="M18 4l3 3-3 3" />
    </svg>
  );
}

export function RepeatIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 18, props.className, props.style)}>
      <path d="M5 11V9a3 3 0 013-3h11" />
      <path d="M16 3l3 3-3 3" />
      <path d="M19 13v2a3 3 0 01-3 3H5" />
      <path d="M8 21l-3-3 3-3" />
    </svg>
  );
}

export function VolumeIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <path d="M4 9.5h3.2L12 5.5v13l-4.8-4H4z" fill="currentColor" stroke="none" />
      <path d="M15.5 9a4.2 4.2 0 010 6M18 6.5a7.8 7.8 0 010 11" />
    </svg>
  );
}

export function VolumeMuteIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <path d="M4 9.5h3.2L12 5.5v13l-4.8-4H4z" fill="currentColor" stroke="none" />
      <path d="M16 9.5l5 5M21 9.5l-5 5" />
    </svg>
  );
}

export function PlusIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 14, props.className, props.style)}>
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

export function PlayCountIcon(props: IconProps) {
  const size = props.size ?? 11;
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor" className={props.className} style={props.style} aria-hidden focusable={false}>
      <path d="M7 4.5v15l13-7.5z" />
    </svg>
  );
}

export function CheckIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <path d="M4.5 12.5l5 5L19.5 6.5" />
    </svg>
  );
}

export function FolderIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 15, props.className, props.style)}>
      <path d="M3 7a2 2 0 012-2h4l2 2.5h8a2 2 0 012 2V17a2 2 0 01-2 2H5a2 2 0 01-2-2z" />
    </svg>
  );
}

export function RefreshIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 15, props.className, props.style)}>
      <path d="M20 11a8 8 0 10-2.2 6.3" />
      <path d="M20 4.5V11h-6.2" />
    </svg>
  );
}

export function ErrorIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7.5v5.5M12 16.2v.3" />
    </svg>
  );
}

export function InfoIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 11v5.5M12 7.6v.3" />
    </svg>
  );
}

export function MusicNoteIcon(props: IconProps) {
  const size = props.size ?? 28;
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" className={props.className} style={props.style} aria-hidden focusable={false}>
      <path d="M9 18V6l10-2v12" />
      <circle cx="6.5" cy="18" r="2.5" />
      <circle cx="16.5" cy="16" r="2.5" />
    </svg>
  );
}
