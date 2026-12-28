/** Pure key mapping shared by the keyboard listener and its contract tests. */
export type PlayerShortcut = 'search' | 'toggle' | 'rewind' | 'forward' | 'previous' | 'next' | 'mute';
type KeyStroke = Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey' | 'repeat' | 'isComposing' | 'defaultPrevented'>;

export function resolveShortcut(key: KeyStroke, interactive: boolean): PlayerShortcut | null {
  if (key.defaultPrevented || key.isComposing || key.altKey || key.metaKey) return null;
  // Explicit search shortcuts may re-focus the top bar even while editing.
  if (key.ctrlKey) {
    return !key.shiftKey && !key.repeat && (key.code === 'KeyK' || key.code === 'KeyF')
      ? 'search' : null;
  }
  if (interactive) return null;
  if (key.key === 'ArrowLeft') return key.shiftKey ? (key.repeat ? null : 'previous') : 'rewind';
  if (key.key === 'ArrowRight') return key.shiftKey ? (key.repeat ? null : 'next') : 'forward';
  if (key.shiftKey || key.repeat) return null;
  if (key.code === 'Space') return 'toggle';
  if (key.code === 'KeyM') return 'mute';
  return null;
}
