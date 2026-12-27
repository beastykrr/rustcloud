import { useEffect, useState } from 'react';
import { artworkUrl } from '../artwork';
import type { ArtworkSize } from '../artwork';
import { MusicNoteIcon } from './Icons';

interface ArtworkProps {
  url?: string | null;
  className: string;
  iconSize?: number;
  size?: ArtworkSize;
}

export function Artwork({ url, className, iconSize = 22, size = 'small' }: ArtworkProps) {
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [url, size]);

  const src = artworkUrl(url, size);

  return (
    <div className={className}>
      {!src || failed ? (
        <div className="art-ph">
          <MusicNoteIcon size={iconSize} />
        </div>
      ) : (
        <img
          src={src}
          alt=""
          loading="lazy"
          decoding="async"
          draggable={false}
          onError={() => setFailed(true)}
        />
      )}
    </div>
  );
}
