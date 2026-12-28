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
