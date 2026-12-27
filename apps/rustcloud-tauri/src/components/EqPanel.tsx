import type { CSSProperties } from 'react';
import { EQ_FREQ_LABELS, EQ_PRESETS } from '../themes';
import { SlidersIcon, XIcon } from './Icons';

interface EqPanelProps {
  enabled: boolean;
  gains: number[];
  activePreset: string | null;
  onToggleEnabled: (on: boolean) => void;
  onBandChange: (index: number, gain: number) => void;
  onBandDragStart: () => void;
  onBandDragEnd: () => void;
  onApplyPreset: (key: string) => void;
  onReset: () => void;
  onClose: () => void;
}

function formatDb(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  if (rounded === 0) return '0.0';
  return `${rounded > 0 ? '+' : ''}${rounded.toFixed(1)}`;
}

export function EqPanel({
  enabled,
  gains,
  activePreset,
  onToggleEnabled,
  onBandChange,
  onBandDragStart,
  onBandDragEnd,
  onApplyPreset,
  onReset,
  onClose,
}: EqPanelProps) {
  return (
    <section className={`eq-panel${enabled ? '' : ' disabled'}`} role="dialog" aria-label="Эквалайзер">
      <div className="eq-head">
        <span className="eq-title">
          <SlidersIcon size={17} />
          Эквалайзер
        </span>
        <button
          type="button"
          className={`switch${enabled ? ' on' : ''}`}
          role="switch"
          aria-checked={enabled}
          aria-label="Включить эквалайзер"
          title={enabled ? 'Выключить эквалайзер' : 'Включить эквалайзер'}
          onClick={() => onToggleEnabled(!enabled)}
        />
        <button type="button" className="icon-btn small-btn" title="Закрыть" aria-label="Закрыть эквалайзер" onClick={onClose}>
          <XIcon size={15} />
        </button>
      </div>

      <div className="eq-presets">
        {EQ_PRESETS.map((preset) => (
          <button
            key={preset.key}
            type="button"
            className={`preset-btn${activePreset === preset.key ? ' active' : ''}`}
            onClick={() => onApplyPreset(preset.key)}
          >
            {preset.label}
          </button>
        ))}
        <button type="button" className="preset-btn preset-reset" onClick={onReset}>
          Сброс
        </button>
      </div>

      <div className="eq-bands">
        {EQ_FREQ_LABELS.map((label, index) => {
          const gain = gains[index] ?? 0;
          const fill = ((gain + 12) / 24) * 100;
          const sliderStyle = { '--fill': `${fill}%` } as CSSProperties;
          return (
            <div className="eq-band" key={label}>
              <div className="eq-db">{formatDb(gain)}</div>
              <div className="eq-slider-wrap">
                <input
                  type="range"
                  className="eq-slider"
                  min={-12}
                  max={12}
                  step={0.5}
                  value={gain}
                  style={sliderStyle}
                  aria-label={`Полоса ${label} Гц`}
                  onPointerDown={onBandDragStart}
                  onPointerUp={onBandDragEnd}
                  onPointerCancel={onBandDragEnd}
                  onBlur={onBandDragEnd}
                  onChange={(event) => onBandChange(index, Number(event.target.value))}
                />
              </div>
              <div className="eq-freq">{label}</div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
