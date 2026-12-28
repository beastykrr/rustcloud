export type ArtworkSize = 'small' | 'large' | 'full';

const SIZE_SUFFIX: Record<ArtworkSize, string> = {
  small: '-t200x200',
  large: '-large',
  full: '-t500x500',
};

/**
 * Rewrite a SoundCloud artwork/avatar URL to the requested rendition.
 * `small` (-t200x200) for grids, queue and mini-player; `large` for avatars;
 * `full` (-t500x500) only for an open track/playlist header and colour extraction.
 */
export function artworkUrl(url: string | null | undefined, size: ArtworkSize = 'small'): string | null {
  if (!url) return null;
  const trimmed = url.trim();
  if (!trimmed) return null;
  const replaced = trimmed.replace(
    /-(?:large|small|tiny|mini|original|t\d+x\d+)\.(jpg|jpeg|png|webp)(\?.*)?$/i,
    `${SIZE_SUFFIX[size]}.$1$2`,
  );
  if (replaced !== trimmed) return replaced;
  // Fallback for URLs that already use an unrecognised suffix: still return a valid URL.
  return trimmed;
}
