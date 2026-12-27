import { useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import type { NavTab, PersistedProfile } from '../types';
import { Artwork } from './Artwork';
import { LogoIcon, QueueIcon, SearchIcon, SlidersIcon, UserIcon, XIcon } from './Icons';

interface NavBarProps {
  activeTab: NavTab | null;
  onTab: (tab: NavTab) => void;
  searchValue: string;
  onSearchValue: (value: string) => void;
  onSearch: (query: string) => void;
  profile: PersistedProfile | null;
  onOpenProfile: () => void;
  eqOpen: boolean;
  eqEnabled: boolean;
  queueOpen: boolean;
  queueCount: number;
  onToggleEq: () => void;
  onToggleQueue: () => void;
}

const TABS: { key: NavTab; label: string }[] = [
  { key: 'home', label: 'Home' },
  { key: 'library', label: 'Library' },
  { key: 'themes', label: 'Themes' },
];

export function NavBar({
  activeTab,
  onTab,
  searchValue,
  onSearchValue,
  onSearch,
  profile,
  onOpenProfile,
  eqOpen,
  eqEnabled,
  queueOpen,
  queueCount,
  onToggleEq,
  onToggleQueue,
}: NavBarProps) {
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onSearch(searchValue);
  };

  return (
    <header className="nav-bar">
      <div className="nav-left">
        <button
          type="button"
          className="nav-logo"
          title="RustCloud — на главную"
          aria-label="RustCloud — на главную"
          onClick={() => onTab('home')}
        >
          <LogoIcon size={24} />
        </button>
        <nav className="sc-nav-tabs" aria-label="Разделы">
          {TABS.map((tab) => (
            <button
              key={tab.key}
              type="button"
              className={`sc-nav-tab${activeTab === tab.key ? ' active' : ''}`}
              onClick={() => onTab(tab.key)}
            >
              {tab.label}
            </button>
          ))}
        </nav>
      </div>

      <form className="nav-search" onSubmit={submit} role="search">
        <input
          value={searchValue}
          onChange={(event) => onSearchValue(event.target.value)}
          placeholder="Поиск треков, артистов и жанров"
          aria-label="Поиск треков"
          autoComplete="off"
          spellCheck={false}
        />
        {searchValue.length > 0 && (
          <button
            type="button"
            className="nav-search-clear"
            title="Очистить"
            aria-label="Очистить строку поиска"
            onClick={() => onSearchValue('')}
          >
            <XIcon size={13} />
          </button>
        )}
        <button type="submit" className="nav-search-go" title="Найти" aria-label="Найти">
          <SearchIcon size={16} />
        </button>
      </form>

      <div className="nav-right">
        <button
          type="button"
          className={`profile-btn${profile ? ' connected' : ''}`}
          title={profile ? `Профиль SoundCloud: ${profile.username}` : 'Подключить профиль SoundCloud'}
          onClick={onOpenProfile}
        >
          {profile ? (
            <>
              {profile.avatar_url ? (
                <Artwork url={profile.avatar_url} className="profile-avatar" iconSize={13} />
              ) : (
                <span className="profile-avatar placeholder">
                  <UserIcon size={13} />
                </span>
              )}
              <span className="profile-name">{profile.username}</span>
            </>
          ) : (
            <>
              <UserIcon size={14} />
              <span className="profile-name">Подключить профиль</span>
            </>
          )}
        </button>

        <button
          type="button"
          className={`icon-btn${eqOpen ? ' active' : ''}`}
          data-tip="Эквалайзер"
          aria-label="Эквалайзер"
          onClick={onToggleEq}
        >
          <SlidersIcon size={18} />
          {eqEnabled && <span className="dot" />}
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
      </div>
    </header>
  );
}

interface ProfileModalProps {
  open: boolean;
  busy: boolean;
  initialUsername?: string;
  onClose: () => void;
  onSubmit: (input: string) => void;
}

export function ProfileModal({ open, busy, initialUsername, onClose, onSubmit }: ProfileModalProps) {
  const [value, setValue] = useState(initialUsername ?? '');
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (open) {
      setValue(initialUsername ?? '');
      window.setTimeout(() => inputRef.current?.focus(), 30);
    }
  }, [open, initialUsername]);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!open) return null;

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = value.trim();
    if (trimmed && !busy) onSubmit(trimmed);
  };

  return (
    <div className="modal-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <form className="profile-modal" role="dialog" aria-label="Подключение профиля SoundCloud" onSubmit={submit}>
        <div className="profile-modal-head">
          <span className="profile-modal-title">Подключить профиль SoundCloud</span>
          <button type="button" className="icon-btn small-btn" title="Закрыть" aria-label="Закрыть" onClick={onClose}>
            <XIcon size={15} />
          </button>
        </div>
        <p className="profile-modal-desc">
          Введите ник или ссылку на публичный профиль — RustCloud подтянет Likes, Playlists и Following.
        </p>
        <input
          ref={inputRef}
          className="profile-modal-input"
          value={value}
          onChange={(event) => setValue(event.target.value)}
          placeholder="например, aac_96k или https://soundcloud.com/aac_96k"
          aria-label="Ник или ссылка на профиль SoundCloud"
          autoComplete="off"
          spellCheck={false}
          disabled={busy}
        />
        <div className="profile-modal-actions">
          <button type="button" className="btn" onClick={onClose} disabled={busy}>
            Отмена
          </button>
          <button type="submit" className="btn primary" disabled={busy || !value.trim()}>
            {busy ? 'Подключаем…' : 'Подключить'}
          </button>
        </div>
      </form>
    </div>
  );
}
