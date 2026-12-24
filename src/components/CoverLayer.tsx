import { useRef, useState } from 'react';
import { bboxToScreen, screenToPdf } from '../geometry';
import type { View } from '../geometry';
import type { BBox, ImageMark, PageSize, RectMark } from '../bridge';
import { bboxFromCorners, clampBBox, rgbCss } from '../marks';

export interface CoverLayerProps {
  pageSize: PageSize;
  view: View;
  rects: RectMark[];
  images: ImageMark[];
  imageUrls: Record<number, string>;
  armed: boolean;
  imageArmed: boolean;
  selectedId: number | null;
  onAdd: (bbox: BBox) => void;
  onAddImage: (bbox: BBox) => void;
  onSelect: (id: number) => void;
}

/** Cover rectangles in edit mode: drag one out, click to select, Delete removes. */
export function CoverLayer({
  pageSize,
  view,
  rects,
  images,
  imageUrls,
  armed,
  imageArmed,
  selectedId,
  onAdd,
  onAddImage,
  onSelect,
}: CoverLayerProps) {
  const drop = (bbox: BBox) => {
    if (armed) onAdd(bbox);
    else if (imageArmed) onAddImage(bbox);
  };
  const surfaceRef = useRef<HTMLDivElement | null>(null);
  const anchorRef = useRef<{ x: number; y: number } | null>(null);
  const [draft, setDraft] = useState<BBox | null>(null);

  const toPdf = (clientX: number, clientY: number) => {
    const rect = surfaceRef.current?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return screenToPdf(clientX - rect.left, clientY - rect.top, view);
  };

  return (
    <>
      {rects.map((rect) => {
        const box = bboxToScreen(rect.bbox, view);
        return (
          <div
            key={rect.id}
            className="cover-rect"
            data-selected={rect.id === selectedId}
            style={{
              left: box.left,
              top: box.top,
              width: box.width,
              height: box.height,
              background: rgbCss(rect.color),
            }}
            onPointerDown={(event) => {
              event.stopPropagation();
              onSelect(rect.id);
            }}
          />
        );
      })}

      {images.map((image) => {
        const box = bboxToScreen(image.bbox, view);
        return (
          <div
            key={`img-${image.id}`}
            className="cover-image"
            data-selected={image.id === selectedId}
            style={{
              left: box.left,
              top: box.top,
              width: box.width,
              height: box.height,
            }}
            onPointerDown={(event) => {
              event.stopPropagation();
              onSelect(image.id);
            }}
          >
            {imageUrls[image.id] ? (
              <img src={imageUrls[image.id]} alt="" draggable={false} />
            ) : (
              <span>IMG</span>
            )}
          </div>
        );
      })}

      {draft && (
        <div
          className="cover-rect cover-rect--draft"
          style={bboxToScreen(draft, view)}
          aria-hidden="true"
        />
      )}

      <div
        ref={surfaceRef}
        className="cover-surface"
        data-armed={armed || imageArmed}
        onPointerDown={(event) => {
          if ((!armed && !imageArmed) || event.button !== 0) return;
          event.currentTarget.setPointerCapture(event.pointerId);
          anchorRef.current = toPdf(event.clientX, event.clientY);
          setDraft(null);
        }}
        onPointerMove={(event) => {
          if ((!armed && !imageArmed) || !anchorRef.current) return;
          setDraft(bboxFromCorners(anchorRef.current, toPdf(event.clientX, event.clientY)));
        }}
        onPointerUp={(event) => {
          if ((!armed && !imageArmed) || !anchorRef.current) return;
          const bbox = clampBBox(
            bboxFromCorners(anchorRef.current, toPdf(event.clientX, event.clientY)),
            pageSize.width,
            pageSize.height,
            8,
            6,
          );
          anchorRef.current = null;
          setDraft(null);
          if (bbox.x1 - bbox.x0 > 6 && bbox.y1 - bbox.y0 > 6) drop(bbox);
        }}
      />
    </>
  );
}