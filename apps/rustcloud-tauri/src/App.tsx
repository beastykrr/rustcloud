import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { api, errText } from './api';
import type {
  AppState,
  AppView,
  HistoryEntry,
  LibrarySub,
  NavTab,
  PersistedProfile,
  Playlist,
  ProfileLibrary,
  RepeatMode,
  Snapshot,
  ThemeSettings,
  ToastItem,
  Track,
} from './types';
import { EQ_PRESETS } from './themes';
import { applyMaterialTheme, rgbToHex } from './themeEngine';
import { TitleBar } from './components/TitleBar';
import { NavBar, ProfileModal } from './components/NavBar';
import { LibraryView } from './components/LibraryView';
import { HomeView } from './components/HomeView';
import { PlaylistView } from './components/PlaylistView';
import { SearchView } from './components/SearchView';
import { ThemesView } from './components/ThemesView';
import { PlayerBar } from './components/PlayerBar';
import { EqPanel } from './components/EqPanel';
import { QueueDrawer } from './components/QueueDrawer';
import { Toasts } from './components/Toasts';

const DEFAULT_THEME: ThemeSettings = {
  baseMode: 'material-dark',
  dynamicCover: true,
  seedColor: '#FF5500',
  tintStrength: 45,
  customCssName: '',
};

interface NavState {
  view: AppView;
  back: AppView[];
  forward: AppView[];
}

const INITIAL_NAV: NavState = { view: { name: 'library' }, back: [], forward: [] };

function sameView(a: AppView, b: AppView): boolean {
  if (a.name !== b.name) return false;
  if (a.name === 'playlist' && b.name === 'playlist') return a.id === b.id;
  if (a.name === 'search' && b.name === 'search') return a.query === b.query;
  return true;
}

export default function App() {
  // ---- navigation -----------------------------------------------------------------------
  const [nav, setNav] = useState<NavState>(INITIAL_NAV);
  const [libSub, setLibSub] = useState<LibrarySub>('overview');

  const navigate = useCallback((next: AppView) => {
    setNav((prev) => {
      if (sameView(prev.view, next)) return prev;
      return { view: next, back: [...prev.back.slice(-29), prev.view], forward: [] };
    });
  }, []);

  const goBack = useCallback(() => {
    setNav((prev) => {
      if (prev.back.length === 0) return prev;
      const previous = prev.back[prev.back.length - 1];
      return { view: previous, back: prev.back.slice(0, -1), forward: [prev.view, ...prev.forward] };
    });
  }, []);

  const goForward = useCallback(() => {
    setNav((prev) => {
      if (prev.forward.length === 0) return prev;
      const next = prev.forward[0];
      return { view: next, back: [...prev.back, prev.view], forward: prev.forward.slice(1) };
    });
  }, []);

  // ---- core state -----------------------------------------------------------------------
  const [booted, setBooted] = useState(false);
  const [theme, setTheme] = useState<ThemeSettings>(DEFAULT_THEME);
  const [profile, setProfile] = useState<PersistedProfile | null>(null);
  const [localLikes, setLocalLikes] = useState<Track[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);

  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [eqOpen, setEqOpen] = useState(false);
  const [queueOpen, setQueueOpen] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastSeq = useRef(0);

  const [eqGains, setEqGains] = useState<number[]>(() => new Array(10).fill(0));
  const eqDragging = useRef(false);
  const lastSnapError = useRef<string | null>(null);

  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [profileBusy, setProfileBusy] = useState(false);

  const [library, setLibrary] = useState<ProfileLibrary | null>(null);
  const [libraryLoading, setLibraryLoading] = useState(false);
  const [discover, setDiscover] = useState<Track[]>([]);
  const [discoverLoading, setDiscoverLoading] = useState(false);

  const [extractedColor, setExtractedColor] = useState<string | null>(null);
  const colorCache = useRef<Map<string, string>>(new Map());
  const extractSeq = useRef(0);

  // ---- themes / custom CSS --------------------------------------------------------------
  const [cssFiles, setCssFiles] = useState<string[]>([]);
  const [cssApplied, setCssApplied] = useState('');
  const [cssError, setCssError] = useState<string | null>(null);
  const [themesDir, setThemesDir] = useState('');

  // ---- search ---------------------------------------------------------------------------
  const [queryInput, setQueryInput] = useState('');
  const [searchedQuery, setSearchedQuery] = useState('');
  const [results, setResults] = useState<Track[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const searchSeq = useRef(0);

  // ---- home -----------------------------------------------------------------------------
  const [homeResults, setHomeResults] = useState<Track[] | null>(null);
  const [homeLabel, setHomeLabel] = useState<string | null>(null);
  const [homeQuery, setHomeQuery] = useState<string | null>(null);
  const [homeLoading, setHomeLoading] = useState(false);
  const [homeError, setHomeError] = useState<string | null>(null);

  // ---- playlist -------------------------------------------------------------------------
  const [playlist, setPlaylist] = useState<Playlist | null>(null);
  const [playlistLoading, setPlaylistLoading] = useState(false);
  const [playlistError, setPlaylistError] = useState<string | null>(null);
  const [playlistReload, setPlaylistReload] = useState(0);

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((toast) => toast.id !== id));
  }, []);

  const pushToast = useCallback((kind: ToastItem['kind'], text: string) => {
    const clean = text.trim();
    if (!clean) return;
    toastSeq.current += 1;
    const id = toastSeq.current;
    setToasts((prev) => {
      if (prev.some((toast) => toast.text === clean && toast.kind === kind)) return prev;
      return [...prev.slice(-4), { id, kind, text: clean }];
    });
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((toast) => toast.id !== id));
    }, 6500);
  }, []);

  // ---- snapshot polling -----------------------------------------------------------------
  const refreshSnapshot = useCallback(async () => {
    try {
      const next = await api.getSnapshot();
      setSnapshot(next);
      if (next.error) {
        if (next.error !== lastSnapError.current) {
          lastSnapError.current = next.error;
          pushToast('error', next.error);
        }
      } else {
        lastSnapError.current = null;
      }
      if (next.errors && next.errors.length > 0) {
        next.errors.forEach((message) => pushToast('error', message));
      }
      if (!eqDragging.current) {
        setEqGains((prev) => {
          const same =
            prev.length === 10 && prev.every((value, index) => Math.abs(value - (next.eq_gains[index] ?? 0)) < 0.01);
          return same ? prev : Array.from(next.eq_gains);
        });
      }
    } catch {
      // backend not ready or shutting down — the next tick retries
    }
  }, [pushToast]);

  const poke = useCallback(
    (ms = 80) => {
      window.setTimeout(() => {
        void refreshSnapshot();
      }, ms);
    },
    [refreshSnapshot],
  );

  useEffect(() => {
    void refreshSnapshot();
    const timer = window.setInterval(() => {
      void refreshSnapshot();
    }, 250);
    return () => window.clearInterval(timer);
  }, [refreshSnapshot]);

  // ---- history polling ------------------------------------------------------------------
  const refreshHistory = useCallback(async () => {
    try {
      const entries = await api.listHistory();
      setHistory(entries);
    } catch {
      // ignored; history is non-critical
    }
  }, []);

  useEffect(() => {
    void refreshHistory();
    const timer = window.setInterval(() => {
      void refreshHistory();
    }, 2500);
    return () => window.clearInterval(timer);
  }, [refreshHistory]);

  // ---- library / discover ---------------------------------------------------------------
  const librarySeq = useRef(0);
  const loadLibrary = useCallback(
    async (userId: number) => {
      const seq = ++librarySeq.current;
      setLibraryLoading(true);
      try {
        const next = await api.getProfileLibrary(userId);
        if (librarySeq.current !== seq) return;
        setLibrary(next);
        if (next.errors && next.errors.length > 0) {
          next.errors.forEach((message) => pushToast('error', message));
        }
      } catch (err) {
        if (librarySeq.current !== seq) return;
        setLibrary(null);
        pushToast('error', errText(err));
      } finally {
        if (librarySeq.current === seq) setLibraryLoading(false);
      }
    },
    [pushToast],
  );

  const loadDiscover = useCallback(async () => {
    setDiscoverLoading(true);
    try {
      const tracks = await api.getDiscoverTracks();
      setDiscover(tracks);
    } catch (err) {
      pushToast('error', errText(err));
    } finally {
      setDiscoverLoading(false);
    }
  }, [pushToast]);

  useEffect(() => {
    void loadDiscover();
  }, [loadDiscover]);

  // ---- boot: load persisted state -------------------------------------------------------
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const loaded = await api.loadAppState();
        if (cancelled) return;
        setTheme({ ...DEFAULT_THEME, ...loaded.theme });
        setProfile(loaded.profile);
        setLocalLikes(loaded.local_likes ?? []);
        setHistory(loaded.history ?? []);
      } catch (err) {
        if (!cancelled) pushToast('error', errText(err));
      } finally {
        if (!cancelled) setBooted(true);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [pushToast]);

  // Fetch profile library once the profile is known.
  const profileUserId = profile?.user_id ?? null;
  useEffect(() => {
    if (!booted || profileUserId === null) return;
    void loadLibrary(profileUserId);
  }, [booted, profileUserId, loadLibrary]);

  // ---- persisted save (debounced) -------------------------------------------------------
  const saveTimer = useRef<number | null>(null);
  const hasSnapshot = snapshot !== null;
  useEffect(() => {
    if (!booted || !hasSnapshot) return;
    const payload: AppState = {
      profile,
      history,
      local_likes: localLikes,
      theme,
      volume: snapshot?.volume ?? 0.8,
      eq: { enabled: snapshot?.eq_enabled ?? false, gains: eqGains },
    };
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(() => {
      api.saveAppState(payload).catch(() => {});
    }, 450);
    return () => {
      if (saveTimer.current) window.clearTimeout(saveTimer.current);
    };
    // history is owned by backend commands; local_likes by toggle_local_like — both are still
    // included in the payload for completeness, so only UI-owned fields need to retrigger saves.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [booted, hasSnapshot, theme, profile, snapshot?.volume, snapshot?.eq_enabled, eqGains]);

  // ---- theme application + dynamic cover colour -----------------------------------------
  useEffect(() => {
    const seed = theme.dynamicCover && extractedColor ? extractedColor : theme.seedColor;
    applyMaterialTheme(seed, theme.baseMode, theme.tintStrength);
  }, [theme.baseMode, theme.seedColor, theme.tintStrength, theme.dynamicCover, extractedColor]);

  const currentIndex = snapshot?.current ?? null;
  const queueTracks = snapshot?.queue_tracks ?? [];
  const currentTrack = currentIndex !== null ? queueTracks[currentIndex] ?? null : null;
  const playing = snapshot?.playing ?? false;
  const eqEnabled = snapshot?.eq_enabled ?? false;
  const activeTrackId = currentTrack?.id ?? null;

  const artworkUrl = currentTrack?.artwork_url ?? null;
  const currentTrackId = currentTrack?.id ?? null;

  useEffect(() => {
    if (!theme.dynamicCover) return;
    if (!artworkUrl) {
      setExtractedColor(null);
      return;
    }
    const cached = colorCache.current.get(artworkUrl);
    if (cached) {
      setExtractedColor(cached);
      return;
    }
    const seq = ++extractSeq.current;
    api
      .extractArtworkColor(artworkUrl)
      .then(([r, g, b]) => {
        const hex = rgbToHex([r, g, b]);
        colorCache.current.set(artworkUrl, hex);
        if (extractSeq.current === seq) setExtractedColor(hex);
      })
      .catch(() => {
        if (extractSeq.current === seq) setExtractedColor(null);
      });
  }, [currentTrackId, artworkUrl, theme.dynamicCover]);

  // ---- custom CSS -----------------------------------------------------------------------
  const refreshThemes = useCallback(async (): Promise<string[]> => {
    try {
      const files = await api.listThemes();
      setCssFiles(files);
      const dir = await api.themesFolderPath();
      setThemesDir(dir);
      return files;
    } catch (err) {
      pushToast('error', errText(err));
      return [];
    }
  }, [pushToast]);

  const applyCss = useCallback(
    async (name: string) => {
      let el = document.getElementById('rc-user-theme') as HTMLStyleElement | null;
      if (!el) {
        el = document.createElement('style');
        el.id = 'rc-user-theme';
        document.head.appendChild(el);
      }
      const trimmed = name.trim();
      if (!trimmed) {
        el.textContent = '';
        setCssApplied('');
        setCssError(null);
        return;
      }
      try {
        const css = await api.readCustomCss(trimmed);
        el.textContent = css;
        setCssApplied(trimmed);
        setCssError(null);
      } catch (err) {
        const message = errText(err);
        setCssError(message);
        setCssApplied('');
        pushToast('error', message);
      }
    },
    [pushToast],
  );

  useEffect(() => {
    if (!booted) return;
    let cancelled = false;
    (async () => {
      const files = await refreshThemes();
      if (cancelled) return;
      if (theme.customCssName && files.includes(theme.customCssName)) {
        await applyCss(theme.customCssName);
      }
    })();
    return () => {
      cancelled = true;
    };
    // Runs once after persisted state boots in; subsequent switches go through selectCustomCss.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [booted]);

  const updateTheme = useCallback((patch: Partial<ThemeSettings>) => {
    setTheme((prev) => ({ ...prev, ...patch }));
  }, []);

  const selectCustomCss = useCallback(
    (name: string) => {
      updateTheme({ customCssName: name });
      void applyCss(name);
    },
    [updateTheme, applyCss],
  );

  const reloadCss = useCallback(async () => {
    await refreshThemes();
    const name = theme.customCssName;
    if (name) {
      await applyCss(name);
      pushToast('info', `Пользовательский CSS перезагружен: ${name}`);
    } else {
      await applyCss('');
      pushToast('info', 'Пользовательский CSS отключён');
    }
  }, [refreshThemes, applyCss, theme.customCssName, pushToast]);

  const openThemesFolder = useCallback(async () => {
    try {
      const dir = await api.openThemesFolder();
      setThemesDir(dir);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  const refreshThemesList = useCallback(async () => {
    const files = await refreshThemes();
    if (theme.customCssName && !files.includes(theme.customCssName)) {
      pushToast('info', `Файл ${theme.customCssName} больше не найден в папке тем`);
    }
  }, [refreshThemes, theme.customCssName, pushToast]);

  // ---- search ---------------------------------------------------------------------------
  const runSearch = useCallback(
    async (raw: string) => {
      const q = raw.trim();
      if (!q) return;
      setQueryInput(q);
      navigate({ name: 'search', query: q });
      const seq = ++searchSeq.current;
      setSearchedQuery(q);
      setSearching(true);
      setSearchError(null);
      try {
        const tracks = await api.searchTracks(q);
        if (searchSeq.current !== seq) return;
        setResults(tracks);
      } catch (err) {
        if (searchSeq.current !== seq) return;
        const message = errText(err);
        setSearchError(message);
        setResults([]);
        pushToast('error', message);
      } finally {
        if (searchSeq.current === seq) setSearching(false);
      }
    },
    [navigate, pushToast],
  );

  // ---- home -----------------------------------------------------------------------------
  const homeSeq = useRef(0);
  const selectHome = useCallback(
    async (query: string | null, label: string | null) => {
      const seq = ++homeSeq.current;
      if (!query) {
        setHomeResults(null);
        setHomeLabel(null);
        setHomeQuery(null);
        setHomeError(null);
        setHomeLoading(false);
        if (discover.length === 0) void loadDiscover();
        return;
      }
      setHomeLabel(label);
      setHomeQuery(query);
      setHomeLoading(true);
      setHomeError(null);
      setHomeResults(null);
      try {
        const tracks = await api.searchTracks(query);
        if (homeSeq.current !== seq) return;
        setHomeResults(tracks);
      } catch (err) {
        if (homeSeq.current !== seq) return;
        const message = errText(err);
        setHomeError(message);
        pushToast('error', message);
      } finally {
        if (homeSeq.current === seq) setHomeLoading(false);
      }
    },
    [discover.length, loadDiscover, pushToast],
  );

  // ---- playlist -------------------------------------------------------------------------
  const playlistViewId = nav.view.name === 'playlist' ? nav.view.id : null;
  useEffect(() => {
    if (playlistViewId === null) return;
    let cancelled = false;
    setPlaylist(null);
    setPlaylistError(null);
    setPlaylistLoading(true);
    api
      .getPlaylistTracks(playlistViewId)
      .then((loaded) => {
        if (!cancelled) setPlaylist(loaded);
      })
      .catch((err) => {
        if (cancelled) return;
        const message = errText(err);
        setPlaylistError(message);
        pushToast('error', message);
      })
      .finally(() => {
        if (!cancelled) setPlaylistLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [playlistViewId, playlistReload, pushToast]);

  // ---- profile connect ------------------------------------------------------------------
  const connectProfile = useCallback(
    async (input: string) => {
      setProfileBusy(true);
      try {
        const info = await api.connectProfile(input);
        setProfile({ username: info.username, user_id: info.id, avatar_url: info.avatar_url });
        setProfileModalOpen(false);
        pushToast('info', `Профиль подключён: ${info.username}`);
        navigate({ name: 'library' });
        void loadLibrary(info.id);
      } catch (err) {
        pushToast('error', errText(err));
      } finally {
        setProfileBusy(false);
      }
    },
    [navigate, loadLibrary, pushToast],
  );

  // ---- playback actions -----------------------------------------------------------------
  const playTrack = useCallback(
    async (track: Track) => {
      try {
        await api.playTrack(track);
        poke(50);
        window.setTimeout(() => void refreshSnapshot(), 350);
        window.setTimeout(() => void refreshHistory(), 700);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast, refreshSnapshot, refreshHistory],
  );

  const playAll = useCallback(
    async (tracks: Track[]) => {
      const playable = tracks.filter(
        (track) =>
          track.id > 0 &&
          track.streamable &&
          track.access !== 'unavailable' &&
          track.access !== 'drm_protected',
      );
      if (playable.length === 0) {
        pushToast('error', 'В плейлисте нет доступных для воспроизведения треков');
        return;
      }
      const first = playable[0];
      const rest = playable.slice(1, 60);
      try {
        await api.playTrack(first);
      } catch (err) {
        pushToast('error', errText(err));
        return;
      }
      poke(50);
      window.setTimeout(() => void refreshSnapshot(), 350);
      window.setTimeout(() => void refreshHistory(), 700);
      pushToast('info', `Плейлист запущен: ${first.title}`);
      void (async () => {
        for (const track of rest) {
          try {
            await api.enqueueTrack(track);
          } catch {
            // skip tracks SoundCloud refuses to stream
          }
        }
      })();
    },
    [poke, pushToast, refreshSnapshot, refreshHistory],
  );

  const togglePause = useCallback(async () => {
    try {
      await api.togglePause();
      poke(50);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [poke, pushToast]);

  const enqueueTrack = useCallback(
    async (track: Track) => {
      try {
        await api.enqueueTrack(track);
        pushToast('info', `Добавлено в очередь: ${track.title}`);
        poke(60);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast],
  );

  const playNext = useCallback(
    async (track: Track) => {
      try {
        await api.playNext(track);
        pushToast('info', `Играет следующим: ${track.title}`);
        poke(60);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast],
  );

  const playerNext = useCallback(async () => {
    try {
      await api.next();
      poke(80);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [poke, pushToast]);

  const playerPrev = useCallback(async () => {
    try {
      await api.prev();
      poke(80);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [poke, pushToast]);

  const seek = useCallback(
    async (ms: number) => {
      try {
        await api.seek(ms);
        poke(100);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast],
  );

  const setVolume = useCallback(
    (value: number) => {
      api.setVolume(Math.max(0, Math.min(2, value))).catch((err) => pushToast('error', errText(err)));
    },
    [pushToast],
  );

  const toggleShuffle = useCallback(async () => {
    const next = !(snapshot?.shuffle ?? false);
    try {
      await api.setShuffle(next);
      poke(60);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [snapshot?.shuffle, poke, pushToast]);

  const cycleRepeat = useCallback(async () => {
    const current = snapshot?.repeat ?? 'off';
    const next: RepeatMode = current === 'off' ? 'all' : current === 'all' ? 'one' : 'off';
    try {
      await api.setRepeat(next);
      poke(60);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [snapshot?.repeat, poke, pushToast]);

  // ---- queue actions --------------------------------------------------------------------
  const queueRemove = useCallback(
    async (index: number) => {
      try {
        await api.queueRemove(index);
        poke(50);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast],
  );

  const queueJump = useCallback(
    async (index: number) => {
      try {
        await api.queueJump(index);
        poke(50);
        window.setTimeout(() => void refreshSnapshot(), 300);
        window.setTimeout(() => void refreshHistory(), 700);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast, refreshSnapshot, refreshHistory],
  );

  const queueClear = useCallback(async () => {
    try {
      await api.queueClear();
      poke(50);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [poke, pushToast]);

  // ---- equaliser ------------------------------------------------------------------------
  const eqSetEnabled = useCallback(
    async (on: boolean) => {
      try {
        await api.eqSetEnabled(on);
        poke(60);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [poke, pushToast],
  );

  const eqSetBand = useCallback(
    (index: number, gain: number) => {
      setEqGains((prev) => {
        const next = [...prev];
        next[index] = gain;
        return next;
      });
      api.eqSetBand(index, gain).catch((err) => pushToast('error', errText(err)));
    },
    [pushToast],
  );

  const eqApplyPreset = useCallback(
    (key: string) => {
      const preset = EQ_PRESETS.find((item) => item.key === key);
      if (preset) setEqGains([...preset.gains]);
      api.eqApplyPreset(key).catch((err) => pushToast('error', errText(err)));
      poke(80);
    },
    [poke, pushToast],
  );

  const eqReset = useCallback(() => {
    setEqGains(new Array(10).fill(0));
    api.eqReset().catch((err) => pushToast('error', errText(err)));
    poke(80);
  }, [poke, pushToast]);

  // ---- local likes / history ------------------------------------------------------------
  const toggleLike = useCallback(async () => {
    if (!currentTrack) return;
    try {
      const liked = await api.toggleLocalLike(currentTrack);
      setLocalLikes((prev) =>
        liked
          ? [currentTrack, ...prev.filter((track) => track.id !== currentTrack.id)]
          : prev.filter((track) => track.id !== currentTrack.id),
      );
      pushToast('info', liked ? `Добавлено в лайки: ${currentTrack.title}` : `Убрано из лайков: ${currentTrack.title}`);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [currentTrack, pushToast]);

  const clearHistory = useCallback(async () => {
    try {
      await api.clearHistory();
      setHistory([]);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  // ---- refresh current section ----------------------------------------------------------
  const refreshCurrent = useCallback(() => {
    const view = nav.view;
    if (view.name === 'library') {
      if (profile) void loadLibrary(profile.user_id);
      void refreshHistory();
      if (discover.length === 0) void loadDiscover();
      return;
    }
    if (view.name === 'home') {
      if (homeQuery) void selectHome(homeQuery, homeLabel);
      else void loadDiscover();
      return;
    }
    if (view.name === 'themes') {
      void reloadCss();
      return;
    }
    if (view.name === 'search') {
      void runSearch(searchedQuery || view.query);
      return;
    }
    if (view.name === 'playlist') {
      setPlaylistReload((value) => value + 1);
    }
  }, [
    nav.view,
    profile,
    loadLibrary,
    refreshHistory,
    discover.length,
    loadDiscover,
    homeQuery,
    homeLabel,
    selectHome,
    reloadCss,
    runSearch,
    searchedQuery,
  ]);

  // ---- derived --------------------------------------------------------------------------
  const isLiked = useMemo(
    () => !!currentTrack && localLikes.some((track) => track.id === currentTrack.id),
    [currentTrack, localLikes],
  );
  const activePreset =
    EQ_PRESETS.find((preset) => preset.gains.every((gain, index) => Math.abs(gain - (eqGains[index] ?? 0)) < 0.05))
      ?.key ?? null;
  const activeTab: NavTab | null =
    nav.view.name === 'home' || nav.view.name === 'library' || nav.view.name === 'themes'
      ? nav.view.name
      : nav.view.name === 'playlist'
        ? 'library'
        : null;
  const queueCount = queueTracks.length;

  return (
    <div className="app-shell">
      <TitleBar
        canBack={nav.back.length > 0}
        canForward={nav.forward.length > 0}
        onBack={goBack}
        onForward={goForward}
        onRefresh={refreshCurrent}
        onThemes={() => navigate({ name: 'themes' })}
      />

      <NavBar
        activeTab={activeTab}
        onTab={(tab) => navigate({ name: tab })}
        searchValue={queryInput}
        onSearchValue={setQueryInput}
        onSearch={(query) => void runSearch(query)}
        profile={profile}
        onOpenProfile={() => setProfileModalOpen(true)}
        eqOpen={eqOpen}
        eqEnabled={eqEnabled}
        queueOpen={queueOpen}
        queueCount={queueCount}
        onToggleEq={() => setEqOpen((open) => !open)}
        onToggleQueue={() => setQueueOpen((open) => !open)}
      />

      <main className="app-main">
        <div className="sheet">
          {nav.view.name === 'library' && (
            <LibraryView
              sub={libSub}
              onSub={setLibSub}
              profile={profile}
              history={history}
              localLikes={localLikes}
              library={library}
              libraryLoading={libraryLoading}
              discover={discover}
              discoverLoading={discoverLoading}
              activeTrackId={activeTrackId}
              playing={playing}
              onPlay={(track) => void playTrack(track)}
              onTogglePause={() => void togglePause()}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
              onOpenPlaylist={(id) => navigate({ name: 'playlist', id })}
              onConnectProfile={() => setProfileModalOpen(true)}
              onClearHistory={() => void clearHistory()}
              onSearch={(query) => void runSearch(query)}
            />
          )}

          {nav.view.name === 'home' && (
            <HomeView
              discover={discover}
              discoverLoading={discoverLoading}
              results={homeResults}
              label={homeLabel}
              loading={homeLoading}
              error={homeError}
              activeTrackId={activeTrackId}
              playing={playing}
              onSelect={(query, label) => void selectHome(query, label)}
              onPlay={(track) => void playTrack(track)}
              onTogglePause={() => void togglePause()}
              onEnqueue={(track) => void enqueueTrack(track)}
            />
          )}

          {nav.view.name === 'themes' && (
            <ThemesView
              theme={theme}
              extractedColor={extractedColor}
              onThemeChange={updateTheme}
              cssFiles={cssFiles}
              customCssName={theme.customCssName}
              cssApplied={cssApplied}
              cssError={cssError}
              themesDir={themesDir}
              onSelectCss={selectCustomCss}
              onOpenFolder={() => void openThemesFolder()}
              onReloadCss={() => void reloadCss()}
              onRefreshThemes={() => void refreshThemesList()}
            />
          )}

          {nav.view.name === 'search' && (
            <SearchView
              searchedQuery={searchedQuery}
              results={results}
              searching={searching}
              error={searchError}
              history={history}
              activeTrackId={activeTrackId}
              playing={playing}
              positionMs={snapshot?.position_ms ?? 0}
              durationMs={snapshot?.duration_ms ?? 0}
              onQuickSearch={(tag) => void runSearch(tag)}
              onPlay={(track) => void playTrack(track)}
              onTogglePause={() => void togglePause()}
              onSeek={(ms) => void seek(ms)}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
            />
          )}

          {nav.view.name === 'playlist' && (
            <PlaylistView
              playlist={playlist}
              loading={playlistLoading}
              error={playlistError}
              activeTrackId={activeTrackId}
              playing={playing}
              positionMs={snapshot?.position_ms ?? 0}
              durationMs={snapshot?.duration_ms ?? 0}
              onRetry={() => setPlaylistReload((value) => value + 1)}
              onPlayAll={(tracks) => void playAll(tracks)}
              onPlay={(track) => void playTrack(track)}
              onTogglePause={() => void togglePause()}
              onSeek={(ms) => void seek(ms)}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
            />
          )}
        </div>
      </main>

      <PlayerBar
        snapshot={snapshot}
        currentTrack={currentTrack}
        playing={playing}
        eqOpen={eqOpen}
        queueOpen={queueOpen}
        liked={isLiked}
        onTogglePause={() => void togglePause()}
        onNext={() => void playerNext()}
        onPrev={() => void playerPrev()}
        onSeek={(ms) => void seek(ms)}
        onVolume={setVolume}
        onToggleShuffle={() => void toggleShuffle()}
        onCycleRepeat={() => void cycleRepeat()}
        onToggleEq={() => setEqOpen((open) => !open)}
        onToggleQueue={() => setQueueOpen((open) => !open)}
        onToggleLike={() => void toggleLike()}
      />

      {eqOpen && (
        <EqPanel
          enabled={eqEnabled}
          gains={eqGains}
          activePreset={activePreset}
          onToggleEnabled={(on) => void eqSetEnabled(on)}
          onBandChange={eqSetBand}
          onBandDragStart={() => {
            eqDragging.current = true;
          }}
          onBandDragEnd={() => {
            eqDragging.current = false;
            poke(40);
          }}
          onApplyPreset={eqApplyPreset}
          onReset={eqReset}
          onClose={() => setEqOpen(false)}
        />
      )}

      <QueueDrawer
        open={queueOpen}
        tracks={queueTracks}
        currentIndex={currentIndex}
        playing={playing}
        onJump={(index) => void queueJump(index)}
        onRemove={(index) => void queueRemove(index)}
        onClear={() => void queueClear()}
        onClose={() => setQueueOpen(false)}
      />

      <ProfileModal
        open={profileModalOpen}
        busy={profileBusy}
        initialUsername={profile?.username}
        onClose={() => setProfileModalOpen(false)}
        onSubmit={(input) => void connectProfile(input)}
      />

      <Toasts items={toasts} onDismiss={dismissToast} />
    </div>
  );
}
