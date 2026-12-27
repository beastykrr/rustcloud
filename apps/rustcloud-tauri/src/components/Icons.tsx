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

export function BackIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <path d="M14.5 5.5L8 12l6.5 6.5" />
    </svg>
  );
}

export function ForwardIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <path d="M9.5 5.5L16 12l-6.5 6.5" />
    </svg>
  );
}

export function FullscreenIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 15, props.className, props.style)}>
      <path d="M4.5 9V4.5H9M19.5 9V4.5H15M4.5 15v4.5H9M19.5 15v4.5H15" />
    </svg>
  );
}

export function GearIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <circle cx="12" cy="12" r="3.1" />
      <path d="M12 2.8v2.4M12 18.8v2.4M4.9 4.9l1.7 1.7M17.4 17.4l1.7 1.7M2.8 12h2.4M18.8 12h2.4M4.9 19.1l1.7-1.7M17.4 6.6l1.7-1.7" />
    </svg>
  );
}

export function MinimizeIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 14, props.className, props.style)} strokeWidth={1.6}>
      <path d="M5 12h14" />
    </svg>
  );
}

export function MaximizeIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 13, props.className, props.style)} strokeWidth={1.6}>
      <rect x="5" y="5" width="14" height="14" rx="1" />
    </svg>
  );
}

export function RestoreIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 13, props.className, props.style)} strokeWidth={1.6}>
      <rect x="4.5" y="7.5" width="12" height="12" rx="1" />
      <path d="M8 7.5V5.5a1 1 0 011-1h9.5a1 1 0 011 1V15a1 1 0 01-1 1h-2" />
    </svg>
  );
}

export function HeartIcon({ filled = false, ...props }: IconProps & { filled?: boolean }) {
  return (
    <svg {...base(props.size ?? 17, props.className, props.style)} fill={filled ? 'currentColor' : 'none'}>
      <path d="M12 20.2s-7.2-4.4-7.2-9.9A4.1 4.1 0 0112 7.6a4.1 4.1 0 017.2 2.7c0 5.5-7.2 9.9-7.2 9.9z" />
    </svg>
  );
}

export function BarsIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 14, props.className, props.style)}>
      <path d="M5 18v-6M9.5 18V6M14 18v-9M18.5 18v-4" />
    </svg>
  );
}

export function UserIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 16, props.className, props.style)}>
      <circle cx="12" cy="8.2" r="3.4" />
      <path d="M5 19.5c.9-3.4 3.6-5.2 7-5.2s6.1 1.8 7 5.2" />
    </svg>
  );
}

export function CommentIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 15, props.className, props.style)}>
      <path d="M4 5.5h16a1 1 0 011 1v9a1 1 0 01-1 1H9.5L5 20.5v-4H4a1 1 0 01-1-1v-9a1 1 0 011-1z" />
    </svg>
  );
}

export function ExternalIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 14, props.className, props.style)}>
      <path d="M14 4h6v6" />
      <path d="M20 4l-9 9" />
      <path d="M10 6H5a1 1 0 00-1 1v12a1 1 0 001 1h12a1 1 0 001-1v-5" />
    </svg>
  );
}

export function EyeIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 15, props.className, props.style)}>
      <path d="M2.5 12s3.6-6.5 9.5-6.5S21.5 12 21.5 12 17.9 18.5 12 18.5 2.5 12 2.5 12z" />
      <circle cx="12" cy="12" r="2.6" />
    </svg>
  );
}

export function EyeOffIcon(props: IconProps) {
  return (
    <svg {...base(props.size ?? 15, props.className, props.style)}>
      <path d="M4 4l16 16" />
      <path d="M9.8 5.8A9.7 9.7 0 0112 5.5c5.9 0 9.5 6.5 9.5 6.5a16.9 16.9 0 01-3 3.9M6.2 7.5A16.4 16.4 0 002.5 12s3.6 6.5 9.5 6.5c1.2 0 2.3-.3 3.3-.7" />
      <path d="M9.9 9.9a3 3 0 004.2 4.2" />
    </svg>
  );
}
