import { DetailLink } from '../detailNavigation';
import type { HistoryEntry, PlayContext, Track } from '../types';
import { formatCount, formatDuration, formatPlayedAt } from '../format';
import { Artwork } from './Artwork';
import { CommentIcon, MusicNoteIcon, NextIcon, PauseIcon, PlayCountIcon, PlayIcon, PlusIcon } from './Icons';

interface HistoryViewProps {
  embedded?: boolean;
  entries: HistoryEntry[];
  activeTrackId: number | null;
  playing: boolean;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
  onClear: () => void;
}

export function HistoryView({
  embedded = false,
  entries,
  activeTrackId,
  playing,
  onPlayContext,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
  onClear,
}: HistoryViewProps) {
  const historyTracks = entries.map((entry) => entry.track);
  return (
    <div className={embedded ? 'history-embedded' : 'view'}>
      <div className="history-head">
        {!embedded && (
          <div>
            <h1 className="view-title">История прослушиваний</h1>
            <p className="view-sub" style={{ marginBottom: 0 }}>
              Последние треки, которые запускались в RustCloud.
            </p>
          </div>
        )}
        {embedded && <div className="block-title">История прослушиваний</div>}
        {entries.length > 0 && (
          <button type="button" className="btn history-clear-btn" onClick={onClear}>
            Очистить историю
          </button>
        )}
      </div>

      {entries.length === 0 ? (
        <div className="message-box">
          <span className="empty-big">
            <MusicNoteIcon size={34} />
          </span>
          <span className="strong">История пока пуста</span>
          <span>Запустите любой трек из поиска — и он появится здесь.</span>
        </div>
      ) : (
        <div className="history-list">
          {entries.map((entry, index) => {
            const { track } = entry;
            const active = activeTrackId === track.id;
            return (
              <div
                key={`${track.id}-${entry.played_at_unix}`}
                className="history-row"
                role="button"
                tabIndex={0}
                onClick={() => {
                  if (active) onTogglePause();
                  else onPlayContext(historyTracks, index);
                }}
                onKeyDown={(event) => {
                  if (event.key === 'Enter' || event.key === ' ') {
                    event.preventDefault();
                    if (active) onTogglePause();
                    else onPlayContext(historyTracks, index);
                  }
                }}
              >
                <Artwork url={track.artwork_url} className="history-art" iconSize={20} />
                <button
                  type="button"
                  className="play-circle small"
                  title={active && playing ? 'Пауза' : 'Слушать'}
                  aria-label={active && playing ? 'Пауза' : `Слушать ${track.title}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    if (active) onTogglePause();
                    else onPlayContext(historyTracks, index);
                  }}
                >
                  {active && playing ? <PauseIcon size={13} /> : <PlayIcon size={12} />}
                </button>
                <div className="history-text">
                  <DetailLink className={active ? "history-title active" : "history-title"} track={track}/>
                  <div className="history-artist">
                    <DetailLink track={track} artist/>
                    {track.genre ? ` · ${track.genre}` : ''} · {formatDuration(track.duration_ms)}
                  </div>
                  <div className="history-likes">
                    <PlayCountIcon size={9} /> {formatCount(track.playback_count)}
                  </div>
                </div>
                <div className="history-side">
                  <span className="history-time">{formatPlayedAt(entry.played_at_unix)}</span>
                  <div className="history-actions">
                    <button
                      type="button"
                      className="icon-btn small-btn"
                      title="В очередь"
                      aria-label="Добавить в очередь"
                      onClick={(event) => {
                        event.stopPropagation();
                        onEnqueue(track);
                      }}
                    >
                      <PlusIcon size={14} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn small-btn"
                      title="Играть следующим"
                      aria-label="Играть следующим"
                      onClick={(event) => {
                        event.stopPropagation();
                        onPlayNext(track);
                      }}
                    >
                      <NextIcon size={13} />
                    </button>
                    {onOpenTrack && (
                      <button
                        type="button"
                        className="icon-btn small-btn"
                        title="Трек и комментарии"
                        aria-label={`Открыть трек и комментарии «${track.title}»`}
                        onClick={(event) => {
                          event.stopPropagation();
                          onOpenTrack(track);
                        }}
                      >
                        <CommentIcon size={13} />
                      </button>
                    )}
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
