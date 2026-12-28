import { INITIAL_NAV, navigateTo, back, forward } from './navigation';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { api, errText } from './api';
import { artworkUrl } from './artwork';
import type {
  AccountStatus,
  AppState,
  AppView,
  HistoryEntry,
  HomeData,
  HomeMix,
  PlaybackPreferences,
  ProfileInfo,
  LibrarySub,
  NavTab,
  PersistedProfile,
  PlayerStatePayload,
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
import { SettingsView } from './components/SettingsView';
import { usePlayerHotkeys } from './usePlayerHotkeys';
import { FeedView } from './components/FeedView';
import { CollectionPage } from './components/CollectionPage';
import { ArtistPage } from './components/ArtistPage';
import { DetailNavigation } from './detailNavigation';
import { SearchView } from './components/SearchView';
import { ThemesView } from './components/ThemesView';
import { PlayerBar } from './components/PlayerBar';
import { TrackPage } from './components/TrackPage';
import { EqualizerView } from './components/EqualizerView';
import { QueueDrawer } from './components/QueueDrawer';
import { Toasts } from './components/Toasts';

const DEFAULT_THEME: ThemeSettings = {
  baseMode: 'material-dark',
  dynamicCover: true,
  seedColor: '#FF5500',
  tintStrength: 45,
  customCssName: '',
  surfaceStyle: 'flat',
  animations_enabled: true,
};

const DEFAULT_PREFERENCES: PlaybackPreferences = {
  minimize_to_tray: true,
  unload_webview_in_tray: true,
  hardware_acceleration: false,
  auto_skip_unavailable: true,
  sync_play_history: false,
  show_visualizer: true,
};

function preferencesFromState(loaded: AppState): PlaybackPreferences {
  return {
    minimize_to_tray: loaded.minimize_to_tray ?? DEFAULT_PREFERENCES.minimize_to_tray,
    unload_webview_in_tray: loaded.unload_webview_in_tray ?? DEFAULT_PREFERENCES.unload_webview_in_tray,
    hardware_acceleration: loaded.hardware_acceleration ?? DEFAULT_PREFERENCES.hardware_acceleration,
    auto_skip_unavailable: loaded.auto_skip_unavailable ?? DEFAULT_PREFERENCES.auto_skip_unavailable,
    sync_play_history: loaded.sync_play_history ?? DEFAULT_PREFERENCES.sync_play_history,
    show_visualizer: loaded.show_visualizer ?? DEFAULT_PREFERENCES.show_visualizer,
  };
}

export default function App() {
  // ---- navigation -----------------------------------------------------------------------
  const [nav, setNav] = useState(INITIAL_NAV);
  const [libSub, setLibSub] = useState<LibrarySub>('overview');

  const navigate = useCallback((next: AppView) => setNav(prev => navigateTo(prev, next)), []);
  const goBack = useCallback(() => setNav(back), []);
  const goForward = useCallback(() => setNav(forward), []);

  // ---- core state -----------------------------------------------------------------------
  const [booted, setBooted] = useState(false);
  const [theme, setTheme] = useState<ThemeSettings>(DEFAULT_THEME);
  const themeRef = useRef(DEFAULT_THEME);
  const themeWriteSeq = useRef(0);
  const [preferences, setPreferences] = useState<PlaybackPreferences>(DEFAULT_PREFERENCES);
  const preferencesRef = useRef(preferences);
  const prefSave = useRef(Promise.resolve());
  const [profile, setProfile] = useState<PersistedProfile | null>(null);
  const [localLikes, setLocalLikes] = useState<Track[]>([]);
  const [history, setHistory] = useState<HistoryEntry[]>([]);

  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const eqOpen = nav.view.name === 'equalizer';
  const [queueOpen, setQueueOpen] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastSeq = useRef(0);

  const [eqGains, setEqGains] = useState<number[]>(() => new Array(10).fill(0));

  const lastSnapError = useRef<string | null>(null);

  const [profileModalOpen, setProfileModalOpen] = useState(false);
  const [profileBusy, setProfileBusy] = useState(false);
  const [accountStatus, setAccountStatus] = useState<AccountStatus | null>(null);
  const [oauthExpired, setOauthExpired] = useState(false);

  const [library, setLibrary] = useState<ProfileLibrary | null>(null);
  const [libraryLoading, setLibraryLoading] = useState(false);
  const [homeData, setHomeData] = useState<HomeData | null>(null);
  const [homeDataLoading, setHomeDataLoading] = useState(false);
  const [homeDataError, setHomeDataError] = useState<string | null>(null);
  const [discoverTracks, setDiscoverTracks] = useState<Track[]>([]);
  const [discoverLoading, setDiscoverLoading] = useState(false);
  const [windowVisible, setWindowVisible] = useState(true);

  const [feed, setFeed] = useState<Track[]>([]);
  const [feedLoading, setFeedLoading] = useState(false);
  const [feedError, setFeedError] = useState<string | null>(null);
  const [feedReload, setFeedReload] = useState(0);

  const [detailRevision, setDetailRevision] = useState(0);

  const [extractedColor, setExtractedColor] = useState<string | null>(null);
  const colorCache = useRef<Map<string, string>>(new Map());
  const extractSeq = useRef(0);
  const rememberArtworkColor = (key: string, hex: string) => {
    const cache = colorCache.current;
    if (cache.has(key)) cache.delete(key);
    while (cache.size >= 256) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
    }
    cache.set(key, hex);
  };

  // ---- themes / custom CSS --------------------------------------------------------------
  const [cssFiles, setCssFiles] = useState<string[]>([]);
  const [cssApplied, setCssApplied] = useState('');
  const [cssError, setCssError] = useState<string | null>(null);
  const [themesDir, setThemesDir] = useState('');

  // ---- search ---------------------------------------------------------------------------
  const [queryInput, setQueryInput] = useState('');
  const [searchedQuery, setSearchedQuery] = useState('');
  const [results, setResults] = useState<Track[]>([]);
  const [collectionResults, setCollectionResults] = useState<Playlist[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const searchSeq = useRef(0);

  // ---- home -----------------------------------------------------------------------------
  const [homeResults, setHomeResults] = useState<Track[] | null>(null);
  const [homeLabel, setHomeLabel] = useState<string | null>(null);
  const [homeQuery, setHomeQuery] = useState<string | null>(null);
  const [homeArtist, setHomeArtist] = useState<ProfileInfo | null>(null);
  const homeSeq = useRef(0);
  const playIntent = useRef(0);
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

  // ---- event-driven snapshot (no idle IPC polling) --------------------------------------
  const applySnapshot = useCallback(
    (next: Snapshot) => {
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
      setEqGains((prev) => {
        const same =
          prev.length === 10 && prev.every((value, index) => Math.abs(value - (next.eq_gains[index] ?? 0)) < 0.01);
        return same ? prev : Array.from(next.eq_gains);
      });
    },
    [pushToast],
  );

  const refreshSnapshot = useCallback(async () => {
    try {
      const next = await api.getSnapshot();
      applySnapshot(next);
    } catch {
      // backend not ready or shutting down
    }
  }, [applySnapshot]);

  // One boot fetch, then the backend pushes `player-state` on change and 1 s while playing.
  useEffect(() => {
    void refreshSnapshot();
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<PlayerStatePayload>('player-state', (event) => {
      const payload = event.payload;
      if (payload.error) {
        if (payload.error !== lastSnapError.current) {
          lastSnapError.current = payload.error;
          pushToast('error', payload.error);
        }
      } else {
        lastSnapError.current = null;
      }
      if (payload.errors && payload.errors.length > 0) {
        payload.errors.forEach((message) => pushToast('error', message));
      }
      setEqGains((prev) => {
        const same =
          prev.length === 10 &&
          prev.every((value, index) => Math.abs(value - (payload.eq_gains[index] ?? 0)) < 0.01);
        return same ? prev : Array.from(payload.eq_gains);
      });
      setSnapshot((prev) => ({
        spectrum: prev?.spectrum ?? [],
        ...payload,
        errors: payload.errors ?? [],
        from_event: true,
      }));
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, [pushToast, refreshSnapshot]);

  // ---- history (loaded on demand, not polled) ------------------------------------------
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
  }, [refreshHistory]);

  // Refresh history shortly after the playing track changes (recorded by the backend observer).
  const currentTrackIdForHistory = snapshot?.queue_index ?? null;
  useEffect(() => {
    if (currentTrackIdForHistory === null) return;
    const timer = window.setTimeout(() => void refreshHistory(), 900);
    return () => window.clearTimeout(timer);
  }, [currentTrackIdForHistory, refreshHistory]);

  // ---- library / discover ---------------------------------------------------------------
  const librarySeq = useRef(0);
  const libraryEdits = useRef<{userId:number; updates: Map<number,{track:Track; liked:boolean}>} | null>(null);
  const loadLibrary = useCallback(
    async (userId: number, force = false) => {
      const seq = ++librarySeq.current;
      const edits = {userId, updates: new Map<number,{track:Track; liked:boolean}>()};
      libraryEdits.current = edits;
      const reconcile = (value: ProfileLibrary): ProfileLibrary => {
        if (!edits.updates.size) return value;
        const added = Array.from(edits.updates.values()).filter(e => e.liked).map(e => e.track);
        return {...value, likes:[...added, ...value.likes.filter(t => !edits.updates.has(t.id))]};
      };
      setLibraryLoading(true);
      try {
        const next = force ? await api.refreshProfileLibrary(userId) : await api.getProfileLibrary(userId);
        if (librarySeq.current !== seq) return;
        setLibrary(reconcile(next));
        if (next.errors && next.errors.length > 0) {
          next.errors.forEach((message) => pushToast('error', message));
        }
        // Cached payload: keep showing it and sync fresh data from SoundCloud in the background.
        if (!force && next.from_cache) {
          try {
            const fresh = await api.refreshProfileLibrary(userId);
            if (librarySeq.current !== seq) return;
            setLibrary(reconcile(fresh));
            if (fresh.errors && fresh.errors.length > 0) {
              fresh.errors.forEach((message) => pushToast('error', message));
            }
          } catch (err) {
            if (librarySeq.current === seq) pushToast('error', errText(err));
          }
        }
      } catch (err) {
        if (librarySeq.current !== seq) return;
        setLibrary(null);
        pushToast('error', errText(err));
      } finally {
        if (librarySeq.current === seq) { libraryEdits.current = null; setLibraryLoading(false); }
      }
    },
    [pushToast],
  );

  const homeDataSeq = useRef(0);
  const loadHomeData = useCallback(
    async (force = false) => {
      const seq = ++homeDataSeq.current;
      setHomeDataLoading(true);
      setHomeDataError(null);
      try {
        const data = await api.getHomeData(force);
        if (homeDataSeq.current !== seq) return;
        setHomeData(data);
      } catch (err) {
        if (homeDataSeq.current !== seq) return;
        const message = errText(err);
        setHomeDataError(message);
        pushToast('error', message);
      } finally {
        if (homeDataSeq.current === seq) setHomeDataLoading(false);
      }
    },
    [pushToast],
  );

  const discoverSeq = useRef(0);
  const loadDiscover = useCallback(async () => {
    const seq = ++discoverSeq.current;
    setDiscoverLoading(true);
    try {
      const tracks = await api.getDiscoverTracks();
      if (discoverSeq.current !== seq) return;
      setDiscoverTracks(tracks);
    } catch (err) {
      if (discoverSeq.current !== seq) return;
      pushToast('error', errText(err));
    } finally {
      if (discoverSeq.current === seq) setDiscoverLoading(false);
    }
  }, [pushToast]);

  // Home payloads are kept only while the Home tab is active and the window is shown.
  const homeTab = nav.view.name === 'home';
  const homeActive = homeTab && windowVisible;
  useEffect(() => {
    if (!homeTab) {
      homeDataSeq.current += 1;
      homeSeq.current += 1;
      playIntent.current += 1;
      setHomeData(null);
      setHomeDataError(null);
      setHomeDataLoading(false);
      setHomeResults(null);
      setHomeError(null);
      setHomeLoading(false);
      setHomeLabel(null);
      setHomeQuery(null);
      setHomeArtist(null);
    }
  }, [homeTab]);
  useEffect(() => {
    homeDataSeq.current += 1;
    homeSeq.current += 1;
    playIntent.current += 1;
    setHomeData(null);
    setHomeDataLoading(false);
    setHomeResults(null);
    setHomeArtist(null);
    setHomeQuery(null);
    setHomeLabel(null);
    if (homeActive && booted) void loadHomeData();
    return () => { homeDataSeq.current += 1; homeSeq.current += 1; playIntent.current += 1; };
  }, [homeActive, booted, profile?.user_id, accountStatus?.connected, loadHomeData]);

  // Discover tracks back the Library cover grid; drop them when the tab is left or hidden.
  const libraryTab = nav.view.name === 'library';
  const libraryActive = libraryTab && windowVisible;
  useEffect(() => {
    if (!libraryTab) {
      discoverSeq.current += 1;
      setDiscoverTracks([]);
      setDiscoverLoading(false);
    }
  }, [libraryTab]);
  useEffect(() => {
    if (!libraryActive) return;
    if (discoverTracks.length === 0) void loadDiscover();
  }, [libraryActive, discoverTracks.length, loadDiscover]);

  // ---- boot: load persisted state -------------------------------------------------------
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const loaded = await api.loadAppState();
        if (cancelled) return;
        themeRef.current = { ...DEFAULT_THEME, ...loaded.theme };
        setTheme(themeRef.current);
        const initialPreferences = preferencesFromState(loaded);
        preferencesRef.current = initialPreferences;
        setPreferences(initialPreferences);
        setProfile(loaded.profile);
        setLocalLikes(loaded.local_likes ?? []);
        setHistory(loaded.history ?? []);
      } catch (err) {
        if (!cancelled) pushToast('error', errText(err));
      } finally {
        if (!cancelled) setBooted(true);
      }
    })();
    api
      .getAccountStatus()
      .then((status) => {
        if (!cancelled) setAccountStatus(status);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [pushToast]);

  // Backend reports a token rejected by SoundCloud (401); drop the dead token state and show a
  // persistent notice instead of letting feed/library requests retry it in a loop.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen('oauth-expired', () => {
      setOauthExpired(true);
      setAccountStatus((prev) => (prev ? { ...prev, connected: false } : prev));
      setFeed([]);
      setFeedError(null);
      setFeedLoading(false);
      pushToast('error', 'OAuth-токен SoundCloud истёк — войдите заново');
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, [pushToast]);

  // Feed: load when the Feed tab is active and OAuth is connected.
  const feedActive = nav.view.name === 'feed' && !!accountStatus?.connected;
  useEffect(() => {
    if (!feedActive) {
      setFeed([]);
      setFeedError(null);
      setFeedLoading(false);
      return;
    }
    let cancelled = false;
    setFeedLoading(true);
    setFeedError(null);
    api
      .getFeed()
      .then((tracks) => {
        if (!cancelled) setFeed(tracks);
      })
      .catch((err) => {
        if (!cancelled) {
          setFeedError(errText(err));
          setFeed([]);
        }
      })
      .finally(() => {
        if (!cancelled) setFeedLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [feedActive, feedReload]);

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

  useEffect(() => {
    document.documentElement.dataset.surface = theme.surfaceStyle ?? 'flat';
    document.documentElement.dataset.motion = theme.animations_enabled === false ? 'off' : 'on';
  }, [theme.surfaceStyle, theme.animations_enabled]);

  // ---- theme application + dynamic cover colour -----------------------------------------
  useEffect(() => {
    const seed = theme.dynamicCover && extractedColor ? extractedColor : theme.seedColor;
    applyMaterialTheme(seed, theme.baseMode, theme.tintStrength);
  }, [theme.baseMode, theme.seedColor, theme.tintStrength, theme.dynamicCover, extractedColor]);

  const currentIndex = snapshot?.queue_index ?? null;
  const queueCount = snapshot?.queue_len ?? 0;
  const queueRev = snapshot?.queue_rev ?? 0;
  const currentTrack = snapshot?.current_track ?? null;
  const discover = discoverTracks;
  const playing = snapshot?.playing ?? false;
  const eqEnabled = snapshot?.eq_enabled ?? false;
  const activeTrackId = currentTrack?.id ?? null;

  const artworkRaw = currentTrack?.artwork_url ?? null;
  const artworkFull = artworkUrl(artworkRaw, 'full');
  const currentTrackId = currentTrack?.id ?? null;

  useEffect(() => {
    if (!theme.dynamicCover) return;
    if (!artworkFull) {
      setExtractedColor(null);
      return;
    }
    const cached = colorCache.current.get(artworkFull);
    if (cached) {
      setExtractedColor(cached);
      return;
    }
    const seq = ++extractSeq.current;
    api
      .extractArtworkColor(artworkFull)
      .then(([r, g, b]) => {
        const hex = rgbToHex([r, g, b]);
        rememberArtworkColor(artworkFull, hex);
        if (extractSeq.current === seq) setExtractedColor(hex);
      })
      .catch(() => {
        if (extractSeq.current === seq) setExtractedColor(null);
      });
  }, [currentTrackId, artworkFull, theme.dynamicCover]);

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
    const next = { ...themeRef.current, ...patch };
    themeRef.current = next;
    setTheme(next);
    const seq = ++themeWriteSeq.current;
    // Dispatch immediately, before a close can destroy the renderer and its timers.
    api.setThemeSettings(next).then((stored) => {
      if (seq !== themeWriteSeq.current) return;
      themeRef.current = stored;
      setTheme(stored);
    }).catch((err) => {
      if (seq === themeWriteSeq.current) pushToast('error', errText(err));
    });
  }, [pushToast]);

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
  const searchQuery = nav.view.name === 'search' ? nav.view.query : null;
  const [searchRevision, setSearchRevision] = useState(0);
  const runSearch = useCallback((raw: string) => {
    const query = raw.trim();
    if (!query) return;
    navigate({ name: 'search', query });
  }, [navigate]);
  useEffect(() => {
    if (!searchQuery || !windowVisible) return;
    const seq = ++searchSeq.current;
    const current = () => searchSeq.current === seq;
    setQueryInput(searchQuery);
    setSearchedQuery(searchQuery);
    setResults([]);
    setCollectionResults([]);
    setSearching(true);
    setSearchError(null);
    const tracks = api.searchTracks(searchQuery).then(value => {
      if (current()) setResults(value);
    }).catch(err => { if (current()) setSearchError(errText(err)); });
    const collections = api.searchCollections(searchQuery).then(value => {
      if (current()) setCollectionResults(value);
    }).catch(err => { if (current()) pushToast('error', 'Поиск коллекций: ' + errText(err)); });
    void Promise.all([tracks, collections]).finally(() => { if (current()) setSearching(false); });
    return () => { ++searchSeq.current; };
  }, [searchQuery, searchRevision, windowVisible, pushToast]);

  // ---- home -----------------------------------------------------------------------------
  const selectHome = useCallback(
    async (query: string | null, label: string | null, artist?: ProfileInfo) => {
      const seq = ++homeSeq.current;
      setHomeArtist(artist ?? null);
      if (!query && !artist) {
        setHomeResults(null);
        setHomeLabel(null);
        setHomeQuery(null);
        setHomeError(null);
        setHomeLoading(false);
        if (!homeData) void loadHomeData();
        return;
      }
      setHomeLabel(label);
      setHomeQuery(query);
      setHomeLoading(true);
      setHomeError(null);
      setHomeResults(null);
      try {
        const tracks = artist ? await api.getArtistTracks(artist.id) : await api.searchTracks(query ?? '');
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
    [homeData, loadHomeData, pushToast],
  );

  // Tray hide: drop temporary UI buffers (search results, home search, track/comments panel)
  // so WebView2 can reclaim the JS heap; restore the active view when shown again.
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    listen<boolean>('window-visibility', (event) => {
      const visible = event.payload;
      setWindowVisible(visible);
      if (!visible) {
        setResults([]);
        setSearchError(null);
        setSearching(false);
        setCollectionResults([]);
        homeSeq.current += 1;
        homeDataSeq.current += 1;
        setHomeResults(null);
        setHomeLoading(false);
        setHomeError(null);
        setHomeData(null);
        setHomeDataError(null);
        setHomeDataLoading(false);
        discoverSeq.current += 1;
        setDiscoverTracks([]);
        setDiscoverLoading(false);
        return;
      }
      if (nav.view.name === 'home' && (homeQuery || homeArtist)) void selectHome(homeQuery, homeLabel, homeArtist ?? undefined);
    })
      .then((fn) => {
        if (disposed) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, [nav.view, homeQuery, homeLabel, homeArtist, selectHome]);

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
        void loadLibrary(info.id, true);
      } catch (err) {
        pushToast('error', errText(err));
      } finally {
        setProfileBusy(false);
      }
    },
    [navigate, loadLibrary, pushToast],
  );

  const loginOauth = useCallback(
    async (token: string) => {
      setProfileBusy(true);
      try {
        const status = await api.loginOauth(token);
        setAccountStatus(status);
        setOauthExpired(false);
        if (status.username && status.user_id) {
          setProfile({ username: status.username, user_id: status.user_id, avatar_url: status.avatar_url });
          void loadLibrary(status.user_id, true);
        }
        setProfileModalOpen(false);
        setFeedReload((value) => value + 1);
        pushToast('info', `OAuth подключён: ${status.username ?? 'SoundCloud'}`);
      } catch (err) {
        pushToast('error', errText(err));
      } finally {
        setProfileBusy(false);
      }
    },
    [loadLibrary, pushToast],
  );

  const logoutOauth = useCallback(async () => {
    setProfileBusy(true);
    try {
      const status = await api.logoutOauth();
      setAccountStatus(status);
      setOauthExpired(false);
      setFeed([]);
      setFeedError(null);
      pushToast('info', 'OAuth-токен удалён');
    } catch (err) {
      pushToast('error', errText(err));
    } finally {
      setProfileBusy(false);
    }
  }, [pushToast]);

  // A single serialized writer prevents rapid toggles from racing with each other.
  const patchPreferences = useCallback((patch: (current: PlaybackPreferences) => Partial<PlaybackPreferences>) => {
    const write = prefSave.current.catch(() => {}).then(async () => {
      const current = preferencesRef.current;
      const stored = await api.setPlaybackPreferences({ ...current, ...patch(current) });
      preferencesRef.current = stored;
      setPreferences(stored);
      setAccountStatus((prev) => prev ? { ...prev, minimize_to_tray: stored.minimize_to_tray } : prev);
    });
    prefSave.current = write;
    return write;
  }, []);
  const savePreferences = useCallback((next: PlaybackPreferences) => {
    const changed = Object.fromEntries(
      (Object.keys(next) as (keyof PlaybackPreferences)[])
        .filter((key) => next[key] !== preferencesRef.current[key])
        .map((key) => [key, next[key]]),
    ) as Partial<PlaybackPreferences>;
    return patchPreferences(() => changed);
  }, [patchPreferences]);

  const setMinimizeToTray = useCallback(async (enabled: boolean) => {
    try {
      await patchPreferences(() => ({ minimize_to_tray: enabled }));
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [patchPreferences, pushToast]);

  const toggleVisualizer = useCallback(async () => {
    try {
      await patchPreferences((current) => ({ show_visualizer: !current.show_visualizer }));
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [patchPreferences, pushToast]);

  const openScSettings = useCallback(async () => {
    try {
      await api.openScSettings();
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  const openExternal = useCallback(
    async (url: string) => {
      try {
        await api.openSoundcloudUrl(url);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast],
  );

  // ---- playback actions -----------------------------------------------------------------
  // All state changes come back through the backend `player-state` event; no polling here.
  const playTrack = useCallback(
    async (track: Track) => {
      playIntent.current += 1;
      try {
        await api.playTrack(track);
        window.setTimeout(() => void refreshHistory(), 700);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast, refreshHistory],
  );

  // Context playback: the backend replaces the queue with the whole list and plays `startIndex`
  // (with shuffle on, the selected track stays first and the rest is shuffled server-side).
  const playContextAt = useCallback(
    async (tracks: Track[], startIndex: number, options?: { shuffled?: boolean; notify?: boolean }) => {
      const request = ++playIntent.current;
      if (tracks.length === 0) {
        pushToast('error', 'Нет треков для воспроизведения');
        return;
      }
      const index = Math.max(0, Math.min(tracks.length - 1, Math.floor(startIndex)));
      try {
        if (options?.shuffled) await api.setShuffle(true);
        if (request !== playIntent.current) return;
        await api.playContext(tracks, index);
        window.setTimeout(() => void refreshHistory(), 700);
        if (options?.notify) {
          const chosen = tracks[index];
          pushToast('info', `${options.shuffled ? 'Перемешано' : 'Запущено'}: ${chosen?.title ?? ''}`);
        }
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast, refreshHistory],
  );

  const openHomeMix = useCallback(async (mix: HomeMix) => {
    const request = ++playIntent.current;
    try {
      if (!mix.track_ids.length) throw new Error('Подборка не содержит треков.');
      const tracks = await api.getHomeMixTracks(mix.track_ids.slice(0, 50));
      if (request !== playIntent.current) return;
      if (!tracks.length) throw new Error('В подборке нет доступных треков.');
      await playContextAt(tracks, 0);
    } catch (err) {
      if (request === playIntent.current) pushToast('error', errText(err));
    }
  }, [playContextAt, pushToast]);

  const playAll = useCallback(
    (tracks: Track[]) => {
      void playContextAt(tracks, 0, { notify: true });
    },
    [playContextAt],
  );

  const shufflePlay = useCallback(
    (tracks: Track[]) => {
      const start = tracks.length > 0 ? Math.floor(Math.random() * tracks.length) : 0;
      void playContextAt(tracks, start, { shuffled: true, notify: true });
    },
    [playContextAt],
  );

  const togglePause = useCallback(async () => {
    playIntent.current += 1;
    try {
      await api.togglePause();
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  const enqueueTrack = useCallback(
    async (track: Track) => {
      try {
        await api.enqueueTrack(track);
        pushToast('info', `Добавлено в очередь: ${track.title}`);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast],
  );

  const playNext = useCallback(
    async (track: Track) => {
      try {
        await api.playNext(track);
        pushToast('info', `Играет следующим: ${track.title}`);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast],
  );

  const playerNext = useCallback(async () => {
    playIntent.current += 1;
    try {
      await api.next();
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  const playerPrev = useCallback(async () => {
    playIntent.current += 1;
    try {
      await api.prev();
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  const seek = useCallback(
    async (ms: number) => {
      try {
        await api.seek(ms);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast],
  );

  const setVolume = useCallback(
    (value: number) => {
      api.setVolume(Math.max(0, Math.min(2, value))).catch((err) => pushToast('error', errText(err)));
    },
    [pushToast],
  );

  const previousVolume = useRef(0.8);
  const toggleMute = useCallback(() => {
    const volume = snapshot?.volume ?? 0.8;
    if (volume > 0.001) {
      previousVolume.current = volume;
      setVolume(0);
    } else {
      setVolume(previousVolume.current || 0.8);
    }
  }, [snapshot?.volume, setVolume]);
  usePlayerHotkeys({
    enabled: booted && windowVisible && !profileModalOpen,
    onSearch: () => {
      const input = document.querySelector<HTMLInputElement>('.nav-search input');
      input?.focus();
      input?.select();
    },
    onTogglePause: () => void togglePause(),
    onSeekBy: (deltaMs) => {
      if (!snapshot?.duration_ms) return;
      void seek(Math.max(0, Math.min(snapshot.duration_ms, snapshot.position_ms + deltaMs)));
    },
    onPrevious: () => void playerPrev(),
    onNext: () => void playerNext(),
    onMute: toggleMute,
  });

  const toggleShuffle = useCallback(async () => {
    const next = !(snapshot?.shuffle ?? false);
    try {
      await api.setShuffle(next);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [snapshot?.shuffle, pushToast]);

  const cycleRepeat = useCallback(async () => {
    const current = snapshot?.repeat ?? 'off';
    const next: RepeatMode = current === 'off' ? 'all' : current === 'all' ? 'one' : 'off';
    try {
      await api.setRepeat(next);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [snapshot?.repeat, pushToast]);

  // ---- queue actions --------------------------------------------------------------------
  const queueRemove = useCallback(
    async (index: number) => {
      try {
        await api.queueRemove(index);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast],
  );

  const queueJump = useCallback(
    async (index: number) => {
      playIntent.current += 1;
      try {
        await api.queueJump(index);
        window.setTimeout(() => void refreshHistory(), 700);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [pushToast, refreshHistory],
  );

  const queueClear = useCallback(async () => {
    playIntent.current += 1;
    try {
      await api.queueClear();
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  // The backend owns authenticated writes; never show a remote success before it confirms.
  const likedIds = useMemo(() => {
    const ids = new Set(localLikes.map(t => t.id));
    if (accountStatus?.connected && accountStatus.user_id === profile?.user_id) {
      for (const t of library?.likes ?? []) ids.add(t.id);
    }
    return ids;
  }, [localLikes, accountStatus, profile?.user_id, library?.likes]);
  const isTrackLiked = useCallback((track: Track) => likedIds.has(track.id), [likedIds]);
  const likeInFlight = useRef(new Set<number>());
  const toggleLike = useCallback(async (track: Track) => {
    if (likeInFlight.current.has(track.id)) return;
    likeInFlight.current.add(track.id);
    try {
      const liked = await api.toggleLike(track, !isTrackLiked(track));
      const update = (list: Track[]) => liked
        ? [track, ...list.filter(t => t.id !== track.id)]
        : list.filter(t => t.id !== track.id);
      setLocalLikes(update);
      if (accountStatus?.connected && accountStatus.user_id === profile?.user_id) {
        if (libraryEdits.current?.userId === accountStatus.user_id) {
          libraryEdits.current?.updates.set(track.id, {track, liked});
        }
        setLibrary(prev => prev && ({...prev, likes: update(prev.likes)}));
      }
      const scope = accountStatus?.connected ? 'SoundCloud' : 'локально';
      pushToast('info', (liked ? 'Добавлено в лайки' : 'Убрано из лайков') + ' (' + scope + '): ' + track.title);
    } catch (err) {
      pushToast('error', errText(err));
    } finally {
      likeInFlight.current.delete(track.id);
    }
  }, [isTrackLiked, accountStatus, profile?.user_id, pushToast]);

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
      if (profile) void loadLibrary(profile.user_id, true);
      void refreshHistory();
      if (discoverTracks.length === 0) void loadDiscover();
      return;
    }
    if (view.name === 'feed') {
      setFeedReload((value) => value + 1);
      return;
    }
    if (view.name === 'home') {
      if (homeQuery || homeArtist) void selectHome(homeQuery, homeLabel, homeArtist ?? undefined);
      else void loadHomeData(true);
      return;
    }
    if (view.name === 'settings') {
      void reloadCss();
      return;
    }
    if (view.name === 'search') {
      setSearchRevision(r => r + 1);
      return;
    }
    if (view.name === 'track' || view.name === 'artist' || view.name === 'equalizer') setDetailRevision(r => r + 1);
    if (view.name === 'playlist') {
      setPlaylistReload((value) => value + 1);
    }
  }, [
    nav.view,
    profile,
    loadLibrary,
    refreshHistory,
    discoverTracks.length,
    loadDiscover,
    loadHomeData,
    homeQuery,
    homeLabel,
    homeArtist,
    selectHome,
    reloadCss,
    runSearch,
    searchedQuery,
  ]);

  const homeLikes = useMemo(() => {
    const seen = new Set<number>();
    return [...localLikes, ...(library?.likes ?? [])].filter((track) => {
      if (seen.has(track.id)) return false;
      seen.add(track.id);
      return true;
    });
  }, [localLikes, library?.likes]);

  // ---- derived --------------------------------------------------------------------------
  const isLiked = !!currentTrack && isTrackLiked(currentTrack);
  const openTrack = useCallback((track: Track) => { setQueueOpen(false); navigate({name: 'track', track}); }, [navigate]);
  const openArtist = useCallback((id: number) => { setQueueOpen(false); navigate({name: 'artist', id}); }, [navigate]);
  const openCollection = useCallback((item: Playlist) => navigate({name: 'playlist', id: item.id}), [navigate]);
  const openEq = useCallback(() => navigate({name: 'equalizer'}), [navigate]);
  const detailLinks = useMemo(() => ({openTrack, openArtist}), [openTrack, openArtist]);
  const activeTab: NavTab | null = ['home','feed','library','equalizer','settings'].includes(nav.view.name)
    ? nav.view.name as NavTab : nav.view.name === 'playlist' ? 'library' : null;
  const [eqLabel, setEqLabel] = useState('EQ');
  useEffect(() => {
    if (nav.view.name !== 'track') return;
    let live = true;
    api.getEqSettings().then(s => {
      if (live) setEqLabel(s.enabled ? (EQ_PRESETS.find(p => p.key === s.preset)?.label || s.preset || 'Свой') : 'Выкл');
    }).catch(() => { if (live) setEqLabel('EQ'); });
    return () => { live = false; };
  }, [nav.view, eqEnabled]);
  const routeKey = nav.view.name === 'track' ? 'track:' + nav.view.track.id
    : nav.view.name === 'artist' || nav.view.name === 'playlist' ? nav.view.name + ':' + nav.view.id
    : nav.view.name === 'search' ? 'search:' + nav.view.query : nav.view.name;

  const mainElement = useRef<HTMLElement>(null);
  useLayoutEffect(() => { if (mainElement.current) mainElement.current.scrollTop = 0; }, [routeKey]);

  const seekToTrack = useCallback(
    async (track: Track, ms: number) => {
      playIntent.current += 1;
      const target = Math.max(0, Math.round(ms));
      if (currentTrack?.id === track.id) {
        await seek(target);
        return;
      }
      try {
        await api.playTrackAt(track, target);
        window.setTimeout(() => void refreshHistory(), 700);
      } catch (err) {
        pushToast('error', errText(err));
      }
    },
    [currentTrack?.id, seek, refreshHistory, pushToast],
  );

  return (
    <DetailNavigation.Provider value={detailLinks}><div className="app-shell">
      <TitleBar
        canBack={nav.back.length > 0}
        canForward={nav.forward.length > 0}
        onBack={goBack}
        onForward={goForward}
        onRefresh={refreshCurrent}
        onSettings={() => navigate({ name: 'settings' })}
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
        onToggleEq={openEq}
        onToggleQueue={() => setQueueOpen((open) => !open)}
      />

      <main ref={mainElement} className="app-main">
        {oauthExpired && (
          <div className="oauth-banner" role="alert">
            <span className="oauth-banner-text">
              OAuth-токен SoundCloud истёк или отклонён. Поиск и воспроизведение работают без входа.
            </span>
            <div className="oauth-banner-actions">
              <button type="button" className="btn primary" onClick={() => setProfileModalOpen(true)}>
                Войти заново
              </button>
              <button type="button" className="btn" onClick={() => setOauthExpired(false)}>
                Скрыть
              </button>
            </div>
          </div>
        )}
        <div className="sheet" key={routeKey}>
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
              onPlayContext={playContextAt}
              onTogglePause={() => void togglePause()}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
              onOpenTrack={openTrack}
              onOpenPlaylist={(id) => navigate({ name: 'playlist', id })}
              onConnectProfile={() => setProfileModalOpen(true)}
              onClearHistory={() => void clearHistory()}
              onArtist={openArtist}
              onPlayAll={playAll}
              onShuffle={shufflePlay}
              onRefreshLibrary={() => {
                if (profile) void loadLibrary(profile.user_id, true);
              }}
            />
          )}

          {nav.view.name === 'feed' && (
            <FeedView
              connected={!!accountStatus?.connected}
              tracks={feed}
              loading={feedLoading}
              error={feedError}
              activeTrackId={activeTrackId}
              playing={playing}
              positionMs={snapshot?.position_ms ?? 0}
              durationMs={snapshot?.duration_ms ?? 0}
              onRefresh={() => setFeedReload((value) => value + 1)}
              onConnect={() => setProfileModalOpen(true)}
              onPlayContext={playContextAt}
              onTogglePause={() => void togglePause()}
              onSeek={(ms) => void seek(ms)}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
              onOpenTrack={openTrack}
            />
          )}

          {nav.view.name === 'home' && (
            <HomeView
              home={homeData}
              likes={homeLikes}
              history={history}
              username={profile?.username ?? null}
              onOpenLikes={() => { setLibSub('likes'); navigate({ name: 'library' }); }}
              onOpenArtist={(artist) => openArtist(artist.id)}
              onOpenMix={(mix) => void openHomeMix(mix)}
              onRefresh={() => void loadHomeData(true)}
              homeLoading={homeDataLoading}
              homeError={homeDataError}
              results={homeResults}
              label={homeLabel}
              loading={homeLoading}
              error={homeError}
              activeTrackId={activeTrackId}
              playing={playing}
              onSelect={(query, label) => void selectHome(query, label)}
              onPlayContext={playContextAt}
              onTogglePause={() => void togglePause()}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
              onOpenTrack={openTrack}
              onOpenPlaylist={(id) => navigate({ name: 'playlist', id })}
            />
          )}

          {nav.view.name === 'settings' && (
            <SettingsView
              preferences={preferences}
              account={accountStatus}
              username={profile?.username ?? null}
              device={snapshot?.device ?? null}
              onSavePreferences={savePreferences}
              onOpenEq={openEq}
              onLogin={() => setProfileModalOpen(true)}
              onLogout={logoutOauth}
              themes={<ThemesView
              hardwareAcceleration={preferences.hardware_acceleration}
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
              />}
            />
          )}

          {nav.view.name === 'search' && (
            <SearchView
              collections={collectionResults}
              onCollection={openCollection}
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
              onPlayContext={playContextAt}
              onTogglePause={() => void togglePause()}
              onSeek={(ms) => void seek(ms)}
              onEnqueue={(track) => void enqueueTrack(track)}
              onPlayNext={(track) => void playNext(track)}
              onOpenTrack={openTrack}
            />
          )}

          {nav.view.name === 'playlist' && (
            <CollectionPage playlist={playlist?.id === nav.view.id ? playlist : null}
              loading={playlistLoading} error={playlistError} activeTrackId={activeTrackId} playing={playing}
              onRetry={() => setPlaylistReload(v => v + 1)} onPlayContext={playContextAt} onTogglePause={togglePause}
              onTrack={openTrack} onArtist={openArtist} onEnqueue={enqueueTrack} onLike={toggleLike}
              isLiked={isTrackLiked} onToast={pushToast}/>
          )}
          {windowVisible && nav.view.name === 'track' && (
            <TrackPage key={detailRevision} track={nav.view.track} isCurrent={activeTrackId === nav.view.track.id}
              playing={playing} positionMs={snapshot?.position_ms ?? 0} durationMs={snapshot?.duration_ms ?? 0}
              oauthConnected={!!accountStatus?.connected} liked={isTrackLiked(nav.view.track)} eqLabel={eqLabel}
              onLike={toggleLike} onPlay={playTrack} onTogglePause={togglePause} onSeekTo={seekToTrack}
              onOpenExternal={openExternal} onEnqueue={enqueueTrack} onPlayNext={playNext}
              onArtist={openArtist} onTrack={openTrack} onEqualizer={openEq} onToast={pushToast}/>
          )}
          {windowVisible && nav.view.name === 'artist' && (
            <ArtistPage key={detailRevision} artistId={nav.view.id} oauthConnected={!!accountStatus?.connected}
              onTrack={openTrack} onCollection={openCollection} onPlayContext={playContextAt}
              activeTrackId={activeTrackId} playing={playing} onTogglePause={togglePause}
              onEnqueue={enqueueTrack} onLike={toggleLike} isLiked={isTrackLiked} onToast={pushToast}/>
          )}
          {windowVisible && nav.view.name === 'equalizer' && (
            <EqualizerView key={detailRevision} playing={playing}/>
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
        showVisualizer={preferences.show_visualizer}
        suspendMiniSpectrum={eqOpen || !windowVisible}
        onToggleVisualizer={() => void toggleVisualizer()}
        onTogglePause={() => void togglePause()}
        onNext={() => void playerNext()}
        onPrev={() => void playerPrev()}
        onSeek={(ms) => void seek(ms)}
        onVolume={setVolume}
        onToggleShuffle={() => void toggleShuffle()}
        onCycleRepeat={() => void cycleRepeat()}
        onToggleEq={openEq}
        onToggleQueue={() => setQueueOpen((open) => !open)}
        onToggleLike={() => { if (currentTrack) void toggleLike(currentTrack); }}
        onOpenTrack={() => {
          if (currentTrack) openTrack(currentTrack);
        }}
      />

      <QueueDrawer
        open={queueOpen}
        queueLen={queueCount}
        queueRev={queueRev}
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
        status={accountStatus}
        onClose={() => setProfileModalOpen(false)}
        onSubmitUsername={(input) => void connectProfile(input)}
        onSubmitToken={(token) => void loginOauth(token)}
        onLogout={() => void logoutOauth()}
        onSetMinimizeToTray={(enabled) => void setMinimizeToTray(enabled)}
        onOpenScSettings={() => void openScSettings()}
      />

      <Toasts items={toasts} onDismiss={dismissToast} />
    </div></DetailNavigation.Provider>
  );
}
