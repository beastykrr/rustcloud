import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  buildPalette,
  contrastRatio,
  parseHex,
  relativeLuminance,
} from '../src/themeEngine.ts';
import type { BaseMode } from '../src/types.ts';

const SEEDS = ['#000000', '#FFFFFF', '#FACC15', '#FF5500'];
const MODES: BaseMode[] = ['material-dark', 'amoled', 'light'];

for (const seed of SEEDS) {
  for (const mode of MODES) {
    test(`on-accent contrast for ${seed} in ${mode} is >= 4.5`, () => {
      const palette = buildPalette(seed, mode, 45);
      const accent = parseHex(palette.colors.accent);
      const onAccent = parseHex(palette.onAccent);
      assert.ok(accent, `accent parses: ${palette.colors.accent}`);
      assert.ok(onAccent, `on-accent parses: ${palette.onAccent}`);
      const ratio = contrastRatio(relativeLuminance(accent), relativeLuminance(onAccent));
      assert.ok(
        ratio >= 4.5,
        `expected contrast >= 4.5, got ${ratio.toFixed(2)} for accent ${palette.colors.accent} / on ${palette.onAccent}`,
      );
    });
  }
}
