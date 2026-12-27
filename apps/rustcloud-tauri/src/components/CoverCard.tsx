import type { Track } from '../types';
import { Artwork } from './Artwork';
import { PauseIcon, PlayIcon, PlusIcon } from './Icons';

interface CoverCardProps {
  track: Track;
  active: boolean;
  playing: boolean;
  onPlay: (track: Track) => void;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
}

export function CoverCard({ track, active, playing, onPlay, onTogglePause, onEnqueue }: CoverCardProps) {
  const handlePlay = () => {
    if (active) onTogglePause();
    else onPlay(track);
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
        <Artwork url={track.artwork_url} className="cover-art" iconSize={34} />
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
