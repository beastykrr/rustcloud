import type { KeyboardEvent } from 'react';
import type { Track } from '../types';
import { Artwork } from './Artwork';
import { MusicNoteIcon, XIcon } from './Icons';

interface QueueDrawerProps {
  open: boolean;
  tracks: Track[];
  currentIndex: number | null;
  playing: boolean;
  onJump: (index: number) => void;
  onRemove: (index: number) => void;
  onClear: () => void;
  onClose: () => void;
}

function PlayingBars({ active }: { active: boolean }) {
  return (
    <span className={`playing-bars${active ? '' : ' paused'}`} aria-label={active ? 'Играет' : 'Пауза'}>
      <span />
      <span />
      <span />
    </span>
  );
}

export function QueueDrawer({
  open,
  tracks,
  currentIndex,
  playing,
  onJump,
  onRemove,
  onClear,
  onClose,
}: QueueDrawerProps) {
  const handleKey = (event: KeyboardEvent<HTMLDivElement>, index: number) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      onJump(index);
    }
  };

  return (
    <aside className={`queue-drawer${open ? ' open' : ''}`} aria-hidden={!open} aria-label="Очередь воспроизведения">
      <div className="queue-head">
        <h3>Очередь</h3>
        <span className="queue-count">{tracks.length}</span>
        <button type="button" className="queue-clear-btn" disabled={tracks.length === 0} onClick={onClear}>
          Очистить
        </button>
        <button type="button" className="icon-btn small-btn" title="Закрыть" aria-label="Закрыть очередь" onClick={onClose}>
          <XIcon size={15} />
        </button>
      </div>

      <div className="queue-list">
        {tracks.length === 0 ? (
          <div className="queue-empty">
            <MusicNoteIcon size={30} />
            <span>Очередь пуста. Добавляйте треки кнопкой «В очередь» или запускайте их из поиска.</span>
          </div>
        ) : (
          tracks.map((track, index) => {
            const current = currentIndex === index;
            return (
              <div
                key={`${track.id}-${index}`}
                className={`queue-item${current ? ' current' : ''}`}
                role="button"
                tabIndex={0}
                title="Перейти к треку"
                onClick={() => onJump(index)}
                onKeyDown={(event) => handleKey(event, index)}
              >
                <span className="queue-index">{current ? <PlayingBars active={playing} /> : index + 1}</span>
                <Artwork url={track.artwork_url} className="queue-art" iconSize={16} />
                <div className="queue-text">
                  <div className="queue-title">{track.title}</div>
                  <div className="queue-artist">{track.artist || 'Неизвестный исполнитель'}</div>
                </div>
                <button
                  type="button"
                  className="queue-remove"
                  title="Убрать из очереди"
                  aria-label={`Убрать «${track.title}» из очереди`}
                  onClick={(event) => {
                    event.stopPropagation();
                    onRemove(index);
                  }}
                >
                  <XIcon size={14} />
                </button>
              </div>
            );
          })
        )}
      </div>
    </aside>
  );
}
