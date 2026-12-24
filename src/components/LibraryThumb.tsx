import { useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { api } from '../bridge';

/** The width a library card asks for: sharp on a 4:3 cover, cheap for sixty. */
export const CARD_THUMB_WIDTH = 168;

/* One request per file and width at a time. The same handout can be on screen
   twice (its card, and the quick look), and both want the same page. */
const inflight = new Map<string, Promise<Blob | null>>();

function fetchThumb(path: string, width: number): Promise<Blob | null> {
  const key = `${width}|${path}`;
  const running = inflight.get(key);
  if (running) return running;
  const job = api
    .libraryThumbnail(path, 0, width)
    .then((bytes) =>
      bytes.length < 12 ? null : new Blob([new Uint8Array(bytes)], { type: 'image/png' }),
    )
    .catch(() => null)
    .finally(() => {
      inflight.delete(key);
    });
  inflight.set(key, job);
  return job;
}

export interface LibraryThumbProps {
  path: string;
  /** The frame the page sits in: a card's cover, or the quick look's box. */
  frameClassName: string;
  width?: number;
  /** Drawn until the page arrives, and kept if it never does. */
  children?: ReactNode;
  /** Bumped when the file behind this card changed on disk, so the cover is asked for
   *  again instead of staying the picture of the file as it was. */
  touch?: number;
}

/**
 * The first page of a closed handout, on its library card.
 *
 * The bytes come from the engine's own thumbnail cache (commands.rs
 * library_thumbnail), which renders the file through a short-lived document
 * handle of its own and keys the result by path, modified time and width.
 * Nothing is asked for until the card is actually on screen, so a folder of
 * sixty handouts fetches the handful the reader can see, not sixty at once.
 */
export function LibraryThumb({
  path,
  frameClassName,
  width = CARD_THUMB_WIDTH,
  children,
  touch = 0,
}: LibraryThumbProps) {
  const frame = useRef<HTMLSpanElement | null>(null);
  const [url, setUrl] = useState<string | null>(null);

  useEffect(() => {
    setUrl(null);
    let live = true;
    let made: string | null = null;
    let observer: IntersectionObserver | null = null;

    const start = () => {
      void fetchThumb(path, width).then((blob) => {
        if (!live || !blob) return;
        made = URL.createObjectURL(blob);
        setUrl(made);
      });
    };

    const node = frame.current;
    if (!node || typeof IntersectionObserver === 'undefined') {
      start();
    } else {
      observer = new IntersectionObserver(
        (entries) => {
          if (!entries.some((entry) => entry.isIntersecting)) return;
          observer?.disconnect();
          start();
        },
        /* A little ahead of the scroll, so a card is painted by the time it
           arrives rather than filling in under the eye. */
        { rootMargin: '240px' },
      );
      observer.observe(node);
    }

    return () => {
      live = false;
      observer?.disconnect();
      if (made) URL.revokeObjectURL(made);
    };
  }, [path, width, touch]);

  return (
    <span className={frameClassName} ref={frame} aria-hidden="true">
      {url ? (
        <img className="lib-thumb" src={url} alt="" draggable={false} />
      ) : (
        children
      )}
    </span>
  );
}
