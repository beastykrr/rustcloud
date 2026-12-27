import { LogoIcon, QueueIcon, SearchIcon, SlidersIcon, VolumeIcon, XIcon } from './Icons';
import type { Snapshot, Tab } from '../types';

interface TopBarProps {
  tab: Tab;
  onTab: (tab: Tab) => void;
  query: string;
  onQueryChange: (value: string) => void;
  onSearch: () => void;
  snapshot: Snapshot | null;
  eqOpen: boolean;
  queueOpen: boolean;
  onToggleEq: () => void;
  onToggleQueue: () => void;
}

const TABS: { key: Tab; label: string }[] = [
  { key: 'search', label: 'Поиск' },
  { key: 'history', label: 'История' },
  { key: 'themes', label: 'Темы' },
];

function shortDevice(device?: string | null): string {
  if (!device) return 'Аудиовыход · 48kHz';
  const match = device.match(/@\s*(\d+)\s*Hz/i);
  let rate = '48kHz';
  if (match) {
    const khz = Number(match[1]) / 1000;
    rate = `${Number.isInteger(khz) ? khz : khz.toFixed(1)}kHz`;
  }
  const name =
    device
      .replace(/\s*@\s*\d+\s*Hz.*$/i, '')
      .replace(/\s*\([^)]*\)\s*/g, ' ')
      .replace(/\s+/g, ' ')
      .trim() || 'Аудиовыход';
  return `${name} · ${rate}`;
}

export function TopBar({
  tab,
  onTab,
  query,
  onQueryChange,
  onSearch,
  snapshot,
  eqOpen,
  queueOpen,
  onToggleEq,
  onToggleQueue,
}: TopBarProps) {
  const queueCount = snapshot?.queue_tracks.length ?? 0;

  return (
    <header className="top-bar">
      <div className="brand-block">
        <div className="brand">
          <span className="brand-mark">
            <LogoIcon size={19} />
          </span>
          <span className="brand-name">RustCloud</span>
        </div>
        <nav className="nav-tabs" aria-label="Разделы">
          {TABS.map((item) => (
            <button
              key={item.key}
              type="button"
              className={`nav-tab${tab === item.key ? ' active' : ''}`}
              onClick={() => onTab(item.key)}
            >
              {item.label}
            </button>
          ))}
        </nav>
      </div>

      <form
        className="search-form"
        onSubmit={(event) => {
          event.preventDefault();
          onSearch();
        }}
      >
        <div className="search-box">
          <span className="search-icon">
            <SearchIcon size={15} />
          </span>
          <input
            value={query}
            onChange={(event) => onQueryChange(event.target.value)}
            placeholder="Искать треки, артистов или жанры…"
            aria-label="Поиск треков"
            autoComplete="off"
            spellCheck={false}
          />
          {query.length > 0 && (
            <button
              type="button"
              className="search-clear"
              title="Очистить"
              aria-label="Очистить строку поиска"
              onClick={() => onQueryChange('')}
            >
              <XIcon size={13} />
            </button>
          )}
        </div>
      </form>

      <div className="top-actions">
        <button
          type="button"
          className={`icon-btn${eqOpen ? ' active' : ''}`}
          data-tip="Эквалайзер"
          aria-label="Эквалайзер"
          onClick={onToggleEq}
        >
          <SlidersIcon size={18} />
          {snapshot?.eq_enabled && <span className="dot" />}
        </button>
        <button
          type="button"
          className={`icon-btn${queueOpen ? ' active' : ''}`}
          data-tip="Очередь воспроизведения"
          aria-label="Очередь воспроизведения"
          onClick={onToggleQueue}
        >
          <QueueIcon size={18} />
          {queueCount > 0 && <span className="badge">{queueCount > 99 ? '99+' : queueCount}</span>}
        </button>
        <div className="device-badge" title={snapshot?.device ?? 'Устройство вывода по умолчанию'}>
          <VolumeIcon size={13} />
          <span className="device-text">{shortDevice(snapshot?.device)}</span>
        </div>
      </div>
    </header>
  );
}
