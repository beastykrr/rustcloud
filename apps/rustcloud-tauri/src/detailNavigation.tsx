import { createContext, useContext } from 'react';
import type { Track } from './types';

export const DetailNavigation = createContext<{
  openTrack: (track: Track) => void;
  openArtist: (id: number) => void;
} | null>(null);

/** Stop row play/queue shortcuts when a keyboard or pointer activates a detail link. */
export function DetailLink({track, artist = false, className}: {track: Track; artist?: boolean; className?: string}) {
  const nav = useContext(DetailNavigation);
  const label = artist ? track.artist || 'Неизвестный исполнитель' : track.title;
  if (!nav || (artist && !track.artist_id)) return <span className={className} title={label}>{label}</span>;
  return <button type="button" className={'detail-link ' + (className ?? '')} title={label}
    onKeyDown={e => e.stopPropagation()}
    onClick={e => { e.stopPropagation(); if (artist) nav.openArtist(track.artist_id!); else nav.openTrack(track); }}>
    {label}
  </button>;
}
