import { useEffect, useLayoutEffect, useRef } from 'react';
import { resolveShortcut } from './hotkeys';

interface PlayerHotkeys {
  enabled: boolean;
  onSearch: () => void;
  onTogglePause: () => void;
  onSeekBy: (deltaMs: number) => void;
  onPrevious: () => void;
  onNext: () => void;
  onMute: () => void;
}

export function usePlayerHotkeys(actions: PlayerHotkeys) {
  const latest = useRef(actions);
  useLayoutEffect(() => { latest.current = actions; }, [actions]);
  useEffect(() => {
    const handle = (event: KeyboardEvent) => {
      const cmd = latest.current;
      if (!cmd.enabled) return;
      const target = event.target;
      const interactive = target instanceof Element && (
        (target instanceof HTMLElement && target.isContentEditable) ||
        !!target.closest('input,textarea,select,button,a[href],summary,[role="button"],[role="slider"],[role="switch"],[role="textbox"],[role="combobox"]')
      );
      const action = resolveShortcut(event, interactive);
      if (!action) return;
      event.preventDefault();
      switch (action) {
        case 'search': cmd.onSearch(); break;
        case 'toggle': cmd.onTogglePause(); break;
        case 'rewind': cmd.onSeekBy(-5000); break;
        case 'forward': cmd.onSeekBy(5000); break;
        case 'previous': cmd.onPrevious(); break;
        case 'next': cmd.onNext(); break;
        case 'mute': cmd.onMute(); break;
      }
    };
    window.addEventListener('keydown', handle);
    return () => window.removeEventListener('keydown', handle);
  }, []);
}
