export interface BuiltinTheme {
  key: string;
  name: string;
  description: string;
  swatches: string[];
}

export const BUILTIN_THEMES: BuiltinTheme[] = [
  {
    key: 'dark',
    name: 'SoundCloud Dark',
    description: 'Классическая тёмная палитра SoundCloud с фирменным оранжевым акцентом.',
    swatches: ['#111111', '#181818', '#FF5500', '#F2F2F2'],
  },
  {
    key: 'amoled',
    name: 'AMOLED Pure Black',
    description: 'Абсолютно чёрный фон и приглушённые поверхности для OLED-экранов.',
    swatches: ['#000000', '#0B0B0B', '#FF5500', '#FFFFFF'],
  },
  {
    key: 'midnight',
    name: 'Midnight Purple (BetterSC)',
    description: 'Глубокий фиолетовый акцент и ночные сине-фиолетовые поверхности в духе BetterSoundCloud.',
    swatches: ['#0E0B1A', '#16112B', '#9B6BFF', '#F1EEFF'],
  },
  {
    key: 'light',
    name: 'SoundCloud Light',
    description: 'Светлое оформление с тёмным текстом и тем же оранжевым акцентом.',
    swatches: ['#F5F5F7', '#FFFFFF', '#FF5500', '#1A1A1A'],
  },
];

export interface EqPreset {
  key: string;
  label: string;
  gains: number[];
}

export const EQ_PRESETS: EqPreset[] = [
  { key: 'flat', label: 'Flat', gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] },
  { key: 'bass_boost', label: 'Bass Boost', gains: [6, 5, 4, 2.5, 1, 0, 0, 0, 0, 0] },
  { key: 'treble_boost', label: 'Treble Boost', gains: [0, 0, 0, 0, 0, 1, 2, 3.5, 4.5, 5.5] },
  { key: 'v_shape', label: 'V-Shape', gains: [4, 3.5, 2, 0, -1.5, -1.5, 0, 2, 3.5, 4.5] },
  { key: 'vocal', label: 'Vocal', gains: [-2, -1.5, 0, 1.5, 3, 3.5, 2.5, 1, 0, -1] },
  { key: 'loudness', label: 'Loudness', gains: [5, 4, 1, 0, -1, -1, 0.5, 2, 4, 5] },
  { key: 'podcast', label: 'Podcast', gains: [-4, -3, 0, 2, 3, 3, 2, 1, -1, -2] },
];

export const EQ_FREQ_LABELS = ['31', '62', '125', '250', '500', '1k', '2k', '4k', '8k', '16k'];
