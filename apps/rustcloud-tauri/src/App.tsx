import { useCallback, useEffect, useRef, useState } from 'react';
import { api, errText } from './api';
import type { HistoryEntry, RepeatMode, Snapshot, Tab, ToastItem, Track } from './types';
import { EQ_PRESETS } from './themes';
import { TopBar } from './components/TopBar';
import { SearchView } from './components/SearchView';
import { HistoryView } from './components/HistoryView';
import { ThemesView } from './components/ThemesView';
import { PlayerBar } from './components/PlayerBar';
import { EqPanel } from './components/EqPanel';
import { QueueDrawer } from './components/QueueDrawer';
import { Toasts } from './components/Toasts';

export default function App() {
  const [tab, setTab] = useState<Tab>('search');
  const [query, setQuery] = useState('');
  const [searchedQuery, setSearchedQuery] = useState('');
  const [results, setResults] = useState<Track[]>([]);
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const searchSeq = useRef(0);

  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [eqOpen, setEqOpen] = useState(false);
  const [queueOpen, setQueueOpen] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastSeq = useRef(0);

  const [eqGains, setEqGains] = useState<number[]>(() => new Array(10).fill(0));
  const eqDragging = useRef(false);
  const lastSnapError = useRef<string | null>(null);

  const [themeKey, setThemeKey] = useState<string>(() => localStorage.getItem('rc-theme') || 'dark');
  const [cssFiles, setCssFiles] = useState<string[]>([]);
  const [customCssName, setCustomCssName] = useState<string>(() => localStorage.getItem('rc-custom-css') || '');
  const [cssApplied, setCssApplied] = useState('');
  const [cssError, setCssError] = useState<string | null>(null);
  const [themesDir, setThemesDir] = useState('');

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

  useEffect(() => {
    if (tab === 'history') void refreshHistory();
  }, [tab, refreshHistory]);

  // ---- themes ---------------------------------------------------------------------------
  useEffect(() => {
    document.documentElement.dataset.theme = themeKey;
    localStorage.setItem('rc-theme', themeKey);
  }, [themeKey]);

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
        localStorage.removeItem('rc-custom-css');
        return;
      }
      try {
        const css = await api.readCustomCss(trimmed);
        el.textContent = css;
        setCssApplied(trimmed);
        setCssError(null);
        localStorage.setItem('rc-custom-css', trimmed);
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
    let cancelled = false;
    (async () => {
      const files = await refreshThemes();
      if (cancelled) return;
      const stored = localStorage.getItem('rc-custom-css') || '';
      if (stored && (files.length === 0 || files.includes(stored))) {
        setCustomCssName(stored);
        await applyCss(stored);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [refreshThemes, applyCss]);

  const selectCustomCss = useCallback(
    (name: string) => {
      setCustomCssName(name);
      void applyCss(name);
    },
    [applyCss],
  );

  const reloadCss = useCallback(async () => {
    await refreshThemes();
    if (customCssName) {
      await applyCss(customCssName);
      pushToast('info', `Пользовательский CSS перезагружен: ${customCssName}`);
    } else {
      await applyCss('');
      pushToast('info', 'Пользовательский CSS отключён');
    }
  }, [refreshThemes, applyCss, customCssName, pushToast]);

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
    if (customCssName && !files.includes(customCssName)) {
      pushToast('info', `Файл ${customCssName} больше не найден в папке тем`);
    }
  }, [refreshThemes, customCssName, pushToast]);

  // ---- search ---------------------------------------------------------------------------
  const runSearch = useCallback(
    async (raw: string) => {
      const q = raw.trim();
      setTab('search');
      setQuery(raw);
      if (!q) {
        searchSeq.current += 1;
        setResults([]);
        setSearchedQuery('');
        setSearchError(null);
        setSearching(false);
        return;
      }
      const seq = searchSeq.current + 1;
      searchSeq.current = seq;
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
    [pushToast],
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

  // ---- history --------------------------------------------------------------------------
  const clearHistory = useCallback(async () => {
    try {
      await api.clearHistory();
      setHistory([]);
    } catch (err) {
      pushToast('error', errText(err));
    }
  }, [pushToast]);

  // ---- derived --------------------------------------------------------------------------
  const currentIndex = snapshot?.current ?? null;
  const queueTracks = snapshot?.queue_tracks ?? [];
  const currentTrack = currentIndex !== null ? queueTracks[currentIndex] ?? null : null;
  const playing = snapshot?.playing ?? false;
  const eqEnabled = snapshot?.eq_enabled ?? false;
  const activePreset =
    EQ_PRESETS.find((preset) => preset.gains.every((gain, index) => Math.abs(gain - (eqGains[index] ?? 0)) < 0.05))
      ?.key ?? null;
  const activeTrackId = currentTrack?.id ?? null;

  return (
    <div className="app-shell">
      <TopBar
        tab={tab}
        onTab={setTab}
        query={query}
        onQueryChange={setQuery}
        onSearch={() => void runSearch(query)}
        snapshot={snapshot}
        eqOpen={eqOpen}
        queueOpen={queueOpen}
        onToggleEq={() => setEqOpen((open) => !open)}
        onToggleQueue={() => setQueueOpen((open) => !open)}
      />

      <main className="app-main">
        {tab === 'search' && (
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

        {tab === 'history' && (
          <HistoryView
            entries={history}
            activeTrackId={activeTrackId}
            playing={playing}
            onPlay={(track) => void playTrack(track)}
            onTogglePause={() => void togglePause()}
            onEnqueue={(track) => void enqueueTrack(track)}
            onPlayNext={(track) => void playNext(track)}
            onClear={() => void clearHistory()}
          />
        )}

        {tab === 'themes' && (
          <ThemesView
            themeKey={themeKey}
            onSelectTheme={setThemeKey}
            cssFiles={cssFiles}
            customCssName={customCssName}
            cssApplied={cssApplied}
            cssError={cssError}
            themesDir={themesDir}
            onSelectCss={selectCustomCss}
            onOpenFolder={() => void openThemesFolder()}
            onReloadCss={() => void reloadCss()}
            onRefreshThemes={() => void refreshThemesList()}
          />
        )}
      </main>

      <PlayerBar
        snapshot={snapshot}
        currentTrack={currentTrack}
        playing={playing}
        eqOpen={eqOpen}
        queueOpen={queueOpen}
        onTogglePause={() => void togglePause()}
        onNext={() => void playerNext()}
        onPrev={() => void playerPrev()}
        onSeek={(ms) => void seek(ms)}
        onVolume={setVolume}
        onToggleShuffle={() => void toggleShuffle()}
        onCycleRepeat={() => void cycleRepeat()}
        onToggleEq={() => setEqOpen((open) => !open)}
        onToggleQueue={() => setQueueOpen((open) => !open)}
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

      <Toasts items={toasts} onDismiss={dismissToast} />
    </div>
  );
}
