import type { Track } from '../types';
import { formatCount } from '../format';
import { Artwork } from './Artwork';
import { CommentIcon, NextIcon, PauseIcon, PlayIcon, PlusIcon } from './Icons';

interface CoverCardProps {
  track: Track;
  active: boolean;
  playing: boolean;
  onPlay: () => void;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
}

export function CoverCard({
  track,
  active,
  playing,
  onPlay,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: CoverCardProps) {
  const handlePlay = () => {
    if (active) onTogglePause();
    else onPlay();
  };

  return (
    <article className={`cover-card${active ? ' active' : ''}`}>
      <div
        className="cover-card-art"
        role="button"
        tabIndex={-1}
        onClick={handlePlay}
        title={active && playing ? 'Пауза' : `Слушать ${track.title}`}
      >
        <Artwork url={track.artwork_url} className="cover-art" iconSize={34} size="small" />
        <button
          type="button"
          className="cover-play"
          title={active && playing ? 'Пауза' : 'Слушать'}
          aria-label={active && playing ? 'Пауза' : `Слушать ${track.title}`}
          onClick={(event) => {
            event.stopPropagation();
            handlePlay();
          }}
        >
          {active && playing ? <PauseIcon size={18} /> : <PlayIcon size={17} />}
        </button>
        <button
          type="button"
          className="cover-enqueue"
          title="Добавить в очередь"
          aria-label={`Добавить «${track.title}» в очередь`}
          onClick={(event) => {
            event.stopPropagation();
            onEnqueue(track);
          }}
        >
          <PlusIcon size={13} />
        </button>
        <button
          type="button"
          className="cover-next"
          title="Играть следующим"
          aria-label={`Играть «${track.title}» следующим`}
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
            className="cover-comments"
            title="Трек и комментарии"
            aria-label={`Открыть трек и комментарии «${track.title}»`}
            onClick={(event) => {
              event.stopPropagation();
              onOpenTrack(track);
            }}
          >
            <CommentIcon size={13} />
            {track.comment_count != null && track.comment_count > 0 && (
              <span className="cover-comment-count">{formatCount(track.comment_count)}</span>
            )}
          </button>
        )}
      </div>
      <div className="cover-title" title={track.title}>
        {track.title}
      </div>
      <div className="cover-artist" title={track.artist || 'Неизвестный исполнитель'}>
        {track.artist || 'Неизвестный исполнитель'}
      </div>
    </article>
  );
}
