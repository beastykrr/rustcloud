import { useCallback, useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  BackIcon,
  ForwardIcon,
  FullscreenIcon,
  GearIcon,
  MaximizeIcon,
  MinimizeIcon,
  RefreshIcon,
  RestoreIcon,
  XIcon,
} from './Icons';

interface TitleBarProps {
  canBack: boolean;
  canForward: boolean;
  onBack: () => void;
  onForward: () => void;
  onRefresh: () => void;
  onThemes: () => void;
}

export function TitleBar({ canBack, canForward, onBack, onForward, onRefresh, onThemes }: TitleBarProps) {
  const [maximized, setMaximized] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);

  useEffect(() => {
    let active = true;
    const win = getCurrentWindow();
    const sync = async () => {
      try {
        const [isMax, isFull] = await Promise.all([win.isMaximized(), win.isFullscreen()]);
        if (!active) return;
        setMaximized(isMax);
        setFullscreen(isFull);
      } catch {
        // window state is best-effort; clicks still work
      }
    };
    void sync();
    let unlisten: (() => void) | null = null;
    win
      .onResized(() => {
        void sync();
      })
      .then((stop) => {
        if (active) unlisten = stop;
        else stop();
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const minimize = useCallback(() => {
    getCurrentWindow().minimize().catch(() => {});
  }, []);

  const toggleMaximize = useCallback(() => {
    const win = getCurrentWindow();
    win
      .toggleMaximize()
      .then(() => win.isMaximized())
      .then(setMaximized)
      .catch(() => {});
  }, []);

  const close = useCallback(() => {
    getCurrentWindow().close().catch(() => {});
  }, []);

  const toggleFullscreen = useCallback(() => {
    const win = getCurrentWindow();
    win
      .isFullscreen()
      .then((isFull) => win.setFullscreen(!isFull))
      .then(() => win.isFullscreen())
      .then(setFullscreen)
      .catch(() => {});
  }, []);

  return (
    <header className="title-bar" data-tauri-drag-region>
      <div className="title-left">
        <button
          type="button"
          className="title-btn"
          title="Назад"
          aria-label="Назад"
          disabled={!canBack}
          onClick={onBack}
        >
          <BackIcon size={15} />
        </button>
        <button
          type="button"
          className="title-btn"
          title="Вперёд"
          aria-label="Вперёд"
          disabled={!canForward}
          onClick={onForward}
        >
          <ForwardIcon size={15} />
        </button>
        <button type="button" className="title-btn" title="Обновить раздел" aria-label="Обновить раздел" onClick={onRefresh}>
          <RefreshIcon size={14} />
        </button>
      </div>

      <div className="title-center" data-tauri-drag-region>
        RustCloud
      </div>

      <div className="title-right">
        <button
          type="button"
          className={`title-btn${fullscreen ? ' active' : ''}`}
          title={fullscreen ? 'Выйти из полноэкранного режима' : 'Полный экран'}
          aria-label="Полный экран"
          aria-pressed={fullscreen}
          onClick={toggleFullscreen}
        >
          <FullscreenIcon size={14} />
        </button>
        <button type="button" className="title-btn" title="Темы и настройки" aria-label="Темы и настройки" onClick={onThemes}>
          <GearIcon size={15} />
        </button>
        <span className="title-sep" aria-hidden />
        <button type="button" className="win-btn" title="Свернуть" aria-label="Свернуть окно" onClick={minimize}>
          <MinimizeIcon size={13} />
        </button>
        <button
          type="button"
          className="win-btn"
          title={maximized ? 'Восстановить' : 'Развернуть'}
          aria-label={maximized ? 'Восстановить окно' : 'Развернуть окно'}
          onClick={toggleMaximize}
        >
          {maximized ? <RestoreIcon size={13} /> : <MaximizeIcon size={12} />}
        </button>
        <button type="button" className="win-btn win-close" title="Закрыть" aria-label="Закрыть окно" onClick={close}>
          <XIcon size={14} />
        </button>
      </div>
    </header>
  );
}
