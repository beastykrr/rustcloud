import { useEffect, useRef, useState } from 'react';
import type { FormEvent } from 'react';
import type { AccountStatus, NavTab, PersistedProfile } from '../types';
import { Artwork } from './Artwork';
import { ExternalIcon, EyeIcon, EyeOffIcon, LogoIcon, QueueIcon, SearchIcon, SlidersIcon, UserIcon, XIcon } from './Icons';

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
  { key: 'feed', label: 'Feed' },
  { key: 'library', label: 'Library' },
  { key: 'equalizer', label: 'Equalizer' },
  { key: 'settings', label: 'Settings' },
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
              aria-current={activeTab === tab.key ? 'page' : undefined}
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
                <Artwork url={profile.avatar_url} className="profile-avatar" iconSize={13} size="large" />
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
  status: AccountStatus | null;
  onClose: () => void;
  onSubmitUsername: (input: string) => void;
  onSubmitToken: (token: string) => void;
  onLogout: () => void;
  onSetMinimizeToTray: (enabled: boolean) => void;
  onOpenScSettings: () => void;
}

export function ProfileModal({
  open,
  busy,
  initialUsername,
  status,
  onClose,
  onSubmitUsername,
  onSubmitToken,
  onLogout,
  onSetMinimizeToTray,
  onOpenScSettings,
}: ProfileModalProps) {
  const [tab, setTab] = useState<'nick' | 'token'>('nick');
  const [value, setValue] = useState(initialUsername ?? '');
  const [token, setToken] = useState('');
  const [showToken, setShowToken] = useState(false);
  const nickRef = useRef<HTMLInputElement | null>(null);
  const tokenRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (open) {
      setTab('nick');
      setValue(initialUsername ?? '');
      setToken('');
      setShowToken(false);
      window.setTimeout(() => nickRef.current?.focus(), 30);
    }
  }, [open, initialUsername]);

  useEffect(() => {
    if (!open) return;
    window.setTimeout(() => {
      if (tab === 'nick') nickRef.current?.focus();
      else tokenRef.current?.focus();
    }, 20);
  }, [tab, open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, onClose]);

  if (!open) return null;

  const submitNick = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = value.trim();
    if (trimmed && !busy) onSubmitUsername(trimmed);
  };

  const submitToken = (event: FormEvent) => {
    event.preventDefault();
    const trimmed = token.trim();
    if (trimmed && !busy) onSubmitToken(trimmed);
  };

  const connected = status?.connected ?? false;
  const minimizeToTray = status?.minimize_to_tray ?? true;

  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onMouseDown={(event) => event.target === event.currentTarget && onClose()}
    >
      <div className="profile-modal" role="dialog" aria-label="Профиль SoundCloud">
        <div className="profile-modal-head">
          <span className="profile-modal-title">Профиль SoundCloud</span>
          <button type="button" className="icon-btn small-btn" title="Закрыть" aria-label="Закрыть" onClick={onClose}>
            <XIcon size={15} />
          </button>
        </div>

        {connected && (
          <div className="profile-account-row">
            <span className="profile-account-dot" />
            <span className="profile-account-text">
              OAuth подключён{status?.username ? `: ${status.username}` : ''}
            </span>
            <button type="button" className="btn profile-logout-btn" onClick={onLogout} disabled={busy}>
              Выйти
            </button>
          </div>
        )}

        <div className="profile-tabs" role="tablist" aria-label="Способ подключения">
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'nick'}
            className={`profile-tab${tab === 'nick' ? ' active' : ''}`}
            onClick={() => setTab('nick')}
          >
            По нику (публично)
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === 'token'}
            className={`profile-tab${tab === 'token' ? ' active' : ''}`}
            onClick={() => setTab('token')}
          >
            Вход по OAuth-токену
          </button>
        </div>

        {tab === 'nick' ? (
          <form onSubmit={submitNick}>
            <p className="profile-modal-desc">
              Введите ник или ссылку на публичный профиль — RustCloud подтянет Likes, Playlists и Following.
            </p>
            <input
              ref={nickRef}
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
        ) : (
          <form onSubmit={submitToken}>
            <p className="profile-modal-desc">
              Токен открывает ленту Feed, приватные плейлисты, лайки и комментарии. Хранится локально в
              settings.json.
            </p>
            <ol className="oauth-steps">
              <li>Откройте soundcloud.com и войдите в свой аккаунт.</li>
              <li>
                Цепочка: <code>soundcloud.com → F12 → Application/Хранилище → Cookies → oauth_token</code>.
              </li>
              <li>Скопируйте значение cookie oauth_token целиком и вставьте его в поле ниже.</li>
            </ol>
            <div className="token-row">
              <input
                ref={tokenRef}
                className="profile-modal-input token-input"
                type={showToken ? 'text' : 'password'}
                value={token}
                onChange={(event) => setToken(event.target.value)}
                placeholder="oauth_token"
                aria-label="OAuth-токен SoundCloud"
                autoComplete="off"
                spellCheck={false}
                disabled={busy}
              />
              <button
                type="button"
                className="icon-btn small-btn token-toggle"
                title={showToken ? 'Скрыть токен' : 'Показать токен'}
                aria-label={showToken ? 'Скрыть токен' : 'Показать токен'}
                aria-pressed={showToken}
                onClick={() => setShowToken((visible) => !visible)}
              >
                {showToken ? <EyeOffIcon size={15} /> : <EyeIcon size={15} />}
              </button>
            </div>
            <div className="profile-modal-actions">
              <button type="button" className="btn" onClick={onClose} disabled={busy}>
                Отмена
              </button>
              <button type="submit" className="btn primary" disabled={busy || !token.trim()}>
                {busy ? 'Проверяем…' : 'Войти по токену'}
              </button>
            </div>
          </form>
        )}

        <div className="profile-modal-footer">
          <button type="button" className="btn profile-settings-btn" onClick={onOpenScSettings}>
            Настройки аккаунта SC
            <ExternalIcon size={13} />
          </button>
          <label className="profile-toggle-row">
            <input
              type="checkbox"
              checked={minimizeToTray}
              disabled={busy}
              onChange={(event) => onSetMinimizeToTray(event.target.checked)}
            />
            <span>Сворачивать в трей при закрытии</span>
          </label>
        </div>
      </div>
    </div>
  );
}
