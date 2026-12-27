import { useEffect, useState } from 'react';
import { MusicNoteIcon } from './Icons';

interface ArtworkProps {
  url?: string | null;
  className: string;
  iconSize?: number;
}

export function Artwork({ url, className, iconSize = 22 }: ArtworkProps) {
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [url]);

  return (
    <div className={className}>
      {!url || failed ? (
        <div className="art-ph">
          <MusicNoteIcon size={iconSize} />
        </div>
      ) : (
        <img src={url} alt="" loading="lazy" draggable={false} onError={() => setFailed(true)} />
      )}
    </div>
  );
}
