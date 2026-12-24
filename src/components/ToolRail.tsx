import { Icon } from './Icon';
import type { IconName } from './Icon';
import type { UiStrings } from '../i18n/translations';
import { INK_COLOURS, INK_WIDTHS } from '../marks';
import type { Tool } from '../marks';

const TOOLS: { tool: Tool; icon: IconName; key: string }[] = [
  { tool: 'select', icon: 'cursor', key: 'V' },
  { tool: 'pen', icon: 'pen', key: 'P' },
  { tool: 'text', icon: 'text', key: 'T' },
];

export interface ToolRailProps {
  strings: UiStrings;
  tool: Tool;
  colourId: string;
  inkWidth: number;
  onTool: (tool: Tool) => void;
  onColour: (id: string) => void;
  onWidth: (width: number) => void;
}

/**
 * The tool strip: select, pen, text, then the ink palette. It sits beside the
 * page rather than in a menu, so switching tools is one click or one key.
 */
export function ToolRail({
  strings,
  tool,
  colourId,
  inkWidth,
  onTool,
  onColour,
  onWidth,
}: ToolRailProps) {
  const label: Record<Tool, string> = {
    select: strings.toolSelect,
    pen: strings.toolPen,
    text: strings.toolText,
  };

  return (
    <div className="tool-rail" role="toolbar" aria-label={strings.toolPen}>
      {TOOLS.map((entry) => (
        <button
          key={entry.tool}
          type="button"
          className="rail-btn"
          data-active={tool === entry.tool}
          aria-pressed={tool === entry.tool}
          aria-label={`${label[entry.tool]} (${entry.key})`}
          title={`${label[entry.tool]} · ${entry.key}`}
          onClick={() => onTool(entry.tool)}
        >
          <Icon name={entry.icon} />
        </button>
      ))}

      <span className="rail-sep" aria-hidden="true" />

      <div className="rail-group" role="group" aria-label={strings.inkColour}>
        {INK_COLOURS.map((colour) => (
          <button
            key={colour.id}
            type="button"
            className="rail-swatch"
            data-active={colourId === colour.id}
            style={{ background: colour.hex }}
            aria-pressed={colourId === colour.id}
            aria-label={colour.id}
            title={colour.id}
            onClick={() => onColour(colour.id)}
          />
        ))}
      </div>

      <span className="rail-sep" aria-hidden="true" />

      <div className="rail-group" role="group" aria-label={strings.inkWidth}>
        {INK_WIDTHS.map((width) => (
          <button
            key={width}
            type="button"
            className="rail-width"
            data-active={inkWidth === width}
            aria-pressed={inkWidth === width}
            aria-label={`${width}`}
            title={`${width} pt`}
            onClick={() => onWidth(width)}
          >
            <span style={{ width: 16, height: Math.max(1.5, width * 1.8) }} />
          </button>
        ))}
      </div>
    </div>
  );
}