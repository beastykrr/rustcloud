import type { BaseMode } from './types';

export const ACCENT_SWATCHES: { name: string; hex: string }[] = [
  { name: 'SoundCloud Orange', hex: '#FF5500' },
  { name: 'Material Violet', hex: '#A855F7' },
  { name: 'Crimson', hex: '#F43F5E' },
  { name: 'Emerald', hex: '#10B981' },
  { name: 'Sky Blue', hex: '#38BDF8' },
  { name: 'Indigo', hex: '#6366F1' },
  { name: 'Amber', hex: '#F59E0B' },
  { name: 'Mint', hex: '#2DD4BF' },
  { name: 'Rose', hex: '#EC4899' },
  { name: 'Mono', hex: '#E5E5E5' },
];

export type Rgb = [number, number, number];

export interface MaterialPalette {
  seed: string;
  baseMode: BaseMode;
  accentHex: string;
  onAccent: string;
  colors: {
    bg: string;
    sheet: string;
    surface: string;
    surfaceHover: string;
    topbar: string;
    border: string;
    accent: string;
    accentHover: string;
    accentSoft: string;
    text: string;
    textMuted: string;
    textDim: string;
    bgGradient: string;
  };
  css: string;
}

const DEFAULT_SEED = '#FF5500';

export function clamp(v: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, v));
}

export function parseHex(hex: string): Rgb | null {
  const trimmed = (hex || '').trim().replace(/^#/, '');
  if (trimmed.length === 3 && /^[0-9a-fA-F]{3}$/.test(trimmed)) {
    return [
      parseInt(trimmed[0] + trimmed[0], 16),
      parseInt(trimmed[1] + trimmed[1], 16),
      parseInt(trimmed[2] + trimmed[2], 16),
    ];
  }
  if (trimmed.length === 6 && /^[0-9a-fA-F]{6}$/.test(trimmed)) {
    return [
      parseInt(trimmed.slice(0, 2), 16),
      parseInt(trimmed.slice(2, 4), 16),
      parseInt(trimmed.slice(4, 6), 16),
    ];
  }
  return null;
}

export function rgbToHex(rgb: Rgb): string {
  return `#${rgb
    .map((c) => Math.round(clamp(c, 0, 255)).toString(16).padStart(2, '0'))
    .join('')}`.toUpperCase();
}

export function normalizeHexColor(input: string): string {
  const rgb = parseHex(input);
  return rgb ? rgbToHex(rgb) : DEFAULT_SEED;
}

export function hexToColorInput(hex: string): string {
  return normalizeHexColor(hex).toLowerCase();
}

export function relativeLuminance(rgb: Rgb): number {
  const [r, g, b] = rgb.map((value) => {
    const channel = clamp(value, 0, 255) / 255;
    return channel <= 0.03928 ? channel / 12.92 : Math.pow((channel + 0.055) / 1.055, 2.4);
  }) as Rgb;
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrastRatio(l1: number, l2: number): number {
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

/** WCAG-based foreground for the accent: dark `#111111` or white. */
export function pickOnAccent(rgb: Rgb): '#111111' | '#FFFFFF' {
  const accentLum = relativeLuminance(rgb);
  const darkLum = relativeLuminance([17, 17, 17]);
  return contrastRatio(accentLum, darkLum) >= contrastRatio(accentLum, 1) ? '#111111' : '#FFFFFF';
}

function mix(a: Rgb, b: Rgb, t: number): Rgb {
  const k = clamp(t, 0, 1);
  return [
    a[0] + (b[0] - a[0]) * k,
    a[1] + (b[1] - a[1]) * k,
    a[2] + (b[2] - a[2]) * k,
  ];
}

function rgbToHsl([r8, g8, b8]: Rgb): [number, number, number] {
  const r = r8 / 255;
  const g = g8 / 255;
  const b = b8 / 255;
  const max = Math.max(r, g, b);
  const min = Math.min(r, g, b);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h: number;
  if (max === r) h = (g - b) / d + (g < b ? 6 : 0);
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return [h * 60, s, l];
}

function hslToRgb(h: number, s: number, l: number): Rgb {
  const hue = ((h % 360) + 360) % 360;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = l - c / 2;
  let rp = 0;
  let gp = 0;
  let bp = 0;
  if (hue < 60) [rp, gp, bp] = [c, x, 0];
  else if (hue < 120) [rp, gp, bp] = [x, c, 0];
  else if (hue < 180) [rp, gp, bp] = [0, c, x];
  else if (hue < 240) [rp, gp, bp] = [0, x, c];
  else if (hue < 300) [rp, gp, bp] = [x, 0, c];
  else [rp, gp, bp] = [c, 0, x];
  return [(rp + m) * 255, (gp + m) * 255, (bp + m) * 255];
}

/** Keep custom seeds usable as accents on the active surface family. */
function tuneAccent(seed: Rgb, baseMode: BaseMode): Rgb {
  const lum = relativeLuminance(seed);
  const [h, s, l] = rgbToHsl(seed);
  if (baseMode === 'light') {
    if (lum > 0.28) {
      let target = l;
      while (target > 0.06 && relativeLuminance(hslToRgb(h, s, target)) > 0.28) {
        target -= 0.025;
      }
      return hslToRgb(h, Math.min(s, 0.94), target);
    }
    return seed;
  }
  if (lum < 0.14) {
    let target = l;
    while (target < 0.82 && relativeLuminance(hslToRgb(h, s, target)) < 0.22) {
      target += 0.025;
    }
    return hslToRgb(h, Math.max(s, 0.32), target);
  }
  return seed;
}

function rgba(rgb: Rgb, alpha: number): string {
  return `rgba(${Math.round(rgb[0])}, ${Math.round(rgb[1])}, ${Math.round(rgb[2])}, ${alpha})`;
}

export function buildPalette(seedHex: string, baseMode: BaseMode, tintStrength: number): MaterialPalette {
  const normalizedSeed = normalizeHexColor(seedHex);
  const seed = parseHex(normalizedSeed) as Rgb;
  const mode: BaseMode =
    baseMode === 'amoled' || baseMode === 'light' ? baseMode : 'material-dark';
  const strength = clamp(Number.isFinite(tintStrength) ? tintStrength : 45, 0, 100) / 100;

  const accentRgb = tuneAccent(seed, mode);
  const accent = rgbToHex(accentRgb);
  const hoverRgb: Rgb = mode === 'light' ? mix(accentRgb, [0, 0, 0], 0.12) : mix(accentRgb, [255, 255, 255], 0.14);
  const accentHover = rgbToHex(hoverRgb);
  const accentSoft = rgba(accentRgb, mode === 'light' ? 0.14 : 0.17);
  const onAccent = pickOnAccent(accentRgb);

  let bg: Rgb;
  let sheet: Rgb;
  let surface: Rgb;
  let surfaceHover: Rgb;
  let topbar: Rgb;
  let border: Rgb;
  let text: Rgb;
  let textMuted: Rgb;
  let textDim: Rgb;

  if (mode === 'amoled') {
    bg = [0, 0, 0];
    sheet = mix([9, 9, 11], seed, strength * 0.15);
    surface = mix([16, 16, 19], seed, strength * 0.19);
    surfaceHover = mix([27, 27, 31], seed, strength * 0.23);
    topbar = mix([5, 5, 7], seed, strength * 0.1);
    border = mix([38, 38, 44], seed, strength * 0.27);
    text = [255, 255, 255];
    textMuted = [166, 166, 176];
    textDim = [112, 112, 122];
  } else if (mode === 'light') {
    bg = mix([245, 245, 247], seed, strength * 0.06);
    sheet = mix([255, 255, 255], seed, strength * 0.025);
    surface = mix([241, 241, 244], seed, strength * 0.07);
    surfaceHover = mix([232, 232, 237], seed, strength * 0.1);
    topbar = mix([255, 255, 255], seed, strength * 0.03);
    border = mix([219, 219, 226], seed, strength * 0.14);
    text = [24, 24, 29];
    textMuted = [91, 91, 104];
    textDim = [137, 137, 150];
  } else {
    bg = mix([16, 16, 18], seed, strength * 0.1);
    sheet = mix([23, 22, 26], seed, strength * 0.13);
    surface = mix([30, 29, 34], seed, strength * 0.16);
    surfaceHover = mix([43, 42, 48], seed, strength * 0.2);
    topbar = mix([19, 18, 22], seed, strength * 0.11);
    border = mix([46, 45, 52], seed, strength * 0.24);
    text = [243, 241, 247];
    textMuted = [169, 166, 179];
    textDim = [120, 117, 127];
  }

  const colors = {
    bg: rgbToHex(bg),
    sheet: rgbToHex(sheet),
    surface: rgbToHex(surface),
    surfaceHover: rgbToHex(surfaceHover),
    topbar: rgbToHex(topbar),
    border: rgbToHex(border),
    accent,
    accentHover,
    accentSoft,
    text: rgbToHex(text),
    textMuted: rgbToHex(textMuted),
    textDim: rgbToHex(textDim),
    bgGradient: `radial-gradient(1100px 480px at 50% -120px, ${rgba(
      accentRgb,
      mode === 'light' ? 0.08 : mode === 'amoled' ? 0.07 : 0.11,
    )}, transparent 70%)`,
  };

  const css = `:root {\n  --sc-bg: ${colors.bg};\n  --sc-sheet: ${colors.sheet};\n  --sc-surface: ${colors.surface};\n  --sc-surface-hover: ${colors.surfaceHover};\n  --sc-topbar: ${colors.topbar};\n  --sc-border: ${colors.border};\n  --sc-accent: ${colors.accent};\n  --sc-accent-hover: ${colors.accentHover};\n  --sc-accent-soft: ${colors.accentSoft};\n  --sc-on-accent: ${onAccent};\n  --sc-text: ${colors.text};\n  --sc-text-muted: ${colors.textMuted};\n  --sc-text-dim: ${colors.textDim};\n  --sc-bg-gradient: ${colors.bgGradient};\n  color-scheme: ${mode === 'light' ? 'light' : 'dark'};\n}\n`;

  return {
    seed: normalizedSeed,
    baseMode: mode,
    accentHex: accent,
    onAccent,
    colors,
    css,
  };
}

/**
 * Write the generated palette into `<style id="rc-material-theme">` appended after the base
 * stylesheet so its `:root` variables win; `<style id="rc-user-theme">` is appended later and
 * can still override any variable.
 */
export function applyMaterialTheme(seedHex: string, baseMode: BaseMode, tintStrength: number): MaterialPalette {
  const palette = buildPalette(seedHex, baseMode, tintStrength);
  let el = document.getElementById('rc-material-theme') as HTMLStyleElement | null;
  if (!el) {
    el = document.createElement('style');
    el.id = 'rc-material-theme';
    document.head.appendChild(el);
  }
  if (el.textContent !== palette.css) el.textContent = palette.css;
  document.documentElement.dataset.baseMode = palette.baseMode;
  document.documentElement.style.colorScheme = palette.baseMode === 'light' ? 'light' : 'dark';
  return palette;
}
