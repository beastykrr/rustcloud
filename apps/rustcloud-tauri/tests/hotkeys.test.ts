import test from 'node:test';
import assert from 'node:assert/strict';
import { resolveShortcut } from '../src/hotkeys.ts';
const base = { key: '', code: '', ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, repeat: false, isComposing: false, defaultPrevented: false };
test('player shortcuts distinguish a seek from skipping a track and mute across keyboard layouts', () => {
  assert.equal(resolveShortcut({ ...base, key: 'ArrowLeft' }, false), 'rewind');
  assert.equal(resolveShortcut({ ...base, key: 'ArrowRight', repeat: true }, false), 'forward');
  assert.equal(resolveShortcut({ ...base, key: 'ArrowLeft', shiftKey: true }, false), 'previous');
  assert.equal(resolveShortcut({ ...base, key: 'ArrowRight', shiftKey: true }, false), 'next');
  assert.equal(resolveShortcut({ ...base, key: 'ь', code: 'KeyM' }, false), 'mute');
  assert.equal(resolveShortcut({ ...base, code: 'Space' }, false), 'toggle');
});
test('editing, focusable controls, composition, repeat toggles and OS shortcuts are left alone', () => {
  for (const code of ['Space', 'KeyM']) {
    assert.equal(resolveShortcut({ ...base, code }, true), null);
    for (const flags of [{ repeat: true }, { isComposing: true }, { defaultPrevented: true }, { altKey: true }, { metaKey: true }, { ctrlKey: true }]) {
      assert.equal(resolveShortcut({ ...base, code, ...flags }, false), null);
    }
  }
  assert.equal(resolveShortcut({ ...base, key: 'ArrowRight', shiftKey: true, repeat: true }, false), null);
});
test('Ctrl+K / Ctrl+F focus search even in an input; Ctrl+Shift+K is not intercepted', () => {
  for (const code of ['KeyK', 'KeyF']) {
    assert.equal(resolveShortcut({ ...base, code, ctrlKey: true }, true), 'search');
    assert.equal(resolveShortcut({ ...base, code, ctrlKey: true, shiftKey: true }, false), null);
  }
});
