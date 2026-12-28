import type { BaseMode, ThemeSettings } from '../types';
import {
  ACCENT_SWATCHES,
  hexToColorInput,
  normalizeHexColor,
  parseHex,
  pickOnAccent,
} from '../themeEngine';
import { CheckIcon, FolderIcon, RefreshIcon } from './Icons';

interface ThemesViewProps {
  hardwareAcceleration?: boolean;
  theme: ThemeSettings;
  extractedColor: string | null;
  onThemeChange: (patch: Partial<ThemeSettings>) => void;
  cssFiles: string[];
  customCssName: string;
  cssApplied: string;
  cssError: string | null;
  themesDir: string;
  onSelectCss: (name: string) => void;
  onOpenFolder: () => void;
  onReloadCss: () => void;
  onRefreshThemes: () => void;
}

const BASE_MODES: { key: BaseMode; label: string }[] = [
  { key: 'material-dark', label: 'Material Dark' },
  { key: 'amoled', label: 'AMOLED Pure Black' },
  { key: 'light', label: 'Light' },
];

export function ThemesView({
  hardwareAcceleration = true,
  theme,
  extractedColor,
  onThemeChange,
  cssFiles,
  customCssName,
  cssApplied,
  cssError,
  themesDir,
  onSelectCss,
  onOpenFolder,
  onReloadCss,
  onRefreshThemes,
}: ThemesViewProps) {
  const currentSeed = normalizeHexColor(theme.seedColor);
  const extractedLabel = extractedColor ? extractedColor.toUpperCase() : null;

  return (
    <div className="themes-view">
      <h2 className="view-title">Оформление и темы</h2>
      <p className="view-sub">
        Material You подстраивает палитру под обложку играющего трека, а пользовательский CSS позволяет переопределить
        любые переменные.
      </p>

      <section className="theme-block rc-surface-options" aria-label="Поверхности и движение">
        <div className="theme-field-label">Стиль поверхности</div>
        <div className="mode-segment" role="group" aria-label="Стиль поверхности">
          {([['flat', 'Обычный'], ['glass', 'Жидкое стекло']] as const).map(([style, label]) => (
            <button key={style} type="button" className={`mode-btn${(theme.surfaceStyle ?? 'flat') === style ? ' active' : ''}`}
              aria-pressed={(theme.surfaceStyle ?? 'flat') === style} onClick={() => onThemeChange({ surfaceStyle: style })}>{label}</button>
          ))}
        </div>
        {theme.surfaceStyle === 'glass' && !hardwareAcceleration && <p className="rc-hint">Для максимально плавного размытия включите аппаратное ускорение GPU в разделе «Общие и окно» (потребуется примерно 140 МБ дополнительной ОЗУ).</p>}
        <label className="rc-setting-row rc-toggle">
          <span><strong>Плавные анимации интерфейса</strong><span>При уменьшении движения в системе анимации отключаются.</span></span>
          <input type="checkbox" role="switch" checked={theme.animations_enabled !== false}
            onChange={e => onThemeChange({ animations_enabled: e.currentTarget.checked })} />
        </label>
      </section>
      <section className="theme-block" aria-label="Material You — динамические цвета">
        <div className="theme-block-head">
          <div className="block-title">Material You · Динамические цвета</div>
          <div className="extracted-color" title="Цвет, извлечённый из обложки текущего трека">
            <span
              className={`extracted-swatch${extractedColor ? '' : ' empty'}`}
              style={extractedColor ? { background: extractedColor } : undefined}
            />
            <span>
              {extractedLabel
                ? `Текущий цвет обложки: ${extractedLabel}`
                : 'Цвет обложки появится при воспроизведении трека'}
            </span>
          </div>
        </div>

        <div className="theme-row">
          <button
            type="button"
            className={`switch${theme.dynamicCover ? ' on' : ''}`}
            role="switch"
            aria-checked={theme.dynamicCover}
            aria-label="Адаптировать цвета под обложку трека (Material You)"
            onClick={() => onThemeChange({ dynamicCover: !theme.dynamicCover })}
          />
          <div className="theme-row-text">
            <div className="theme-row-label">Адаптировать цвета под обложку трека (Material You)</div>
            <div className="theme-row-desc">
              При смене трека RustCloud извлечёт выразительный цвет обложки и плавно перестроит палитру.
            </div>
          </div>
        </div>

        <div className="theme-field">
          <div className="theme-field-label">Базовая тема</div>
          <div className="mode-segment" role="group" aria-label="Базовая тема">
            {BASE_MODES.map((mode) => (
              <button
                key={mode.key}
                type="button"
                className={`mode-btn${theme.baseMode === mode.key ? ' active' : ''}`}
                aria-pressed={theme.baseMode === mode.key}
                onClick={() => onThemeChange({ baseMode: mode.key })}
              >
                {mode.label}
              </button>
            ))}
          </div>
        </div>

        <div className={`theme-field accent-field${theme.dynamicCover ? ' manual-muted' : ''}`}>
          <div className="theme-field-label">
            Акцентный цвет
            {theme.dynamicCover && (
              <span className="field-note"> · запасной акцент, пока обложка не задаёт свой</span>
            )}
          </div>
          <div className="swatch-row">
            {ACCENT_SWATCHES.map((swatch) => {
              const active = currentSeed === swatch.hex.toUpperCase();
              const rgb = parseHex(swatch.hex);
              const checkColor = rgb ? pickOnAccent(rgb) : '#FFFFFF';
              return (
                <button
                  key={swatch.hex}
                  type="button"
                  className={`accent-swatch${active ? ' active' : ''}${theme.dynamicCover ? ' standby' : ''}`}
                  style={{ background: swatch.hex }}
                  title={`${swatch.name} · ${swatch.hex}`}
                  aria-label={`${swatch.name} ${swatch.hex}`}
                  aria-pressed={active}
                  onClick={() => onThemeChange({ seedColor: swatch.hex.toUpperCase() })}
                >
                  {active && (
                    <span className="swatch-check" style={{ color: checkColor }}>
                      <CheckIcon size={15} />
                    </span>
                  )}
                </button>
              );
            })}
            <label
              className={`custom-color${theme.dynamicCover ? ' standby' : ''}`}
              title="Свой цвет (HEX)"
            >
              <input
                type="color"
                value={hexToColorInput(currentSeed)}
                aria-label="Свой акцентный цвет"
                onChange={(event) => onThemeChange({ seedColor: normalizeHexColor(event.target.value) })}
              />
              <span className="custom-color-label">{currentSeed}</span>
            </label>
          </div>
        </div>

        <div className="theme-field">
          <div className="tint-head">
            <span className="theme-field-label">Насыщенность оттенка поверхностей</span>
            <span className="tint-value">{theme.tintStrength}%</span>
          </div>
          <div className="tint-row">
            <input
              type="range"
              className="sc-range tint-range"
              min={0}
              max={100}
              step={1}
              value={theme.tintStrength}
              style={{ ['--fill' as string]: `${theme.tintStrength}%` }}
              aria-label="Насыщенность оттенка поверхностей"
              onChange={(event) => onThemeChange({ tintStrength: Number(event.target.value) })}
            />
          </div>
          <div className="tint-scale">
            <span>0% — строго нейтральный фон</span>
            <span>40–100% — мягкий оттенок</span>
          </div>
        </div>
      </section>

      <div className="section-heading">
        <span>Пользовательский CSS</span>
      </div>
      <section className="css-panel">
        <div className="css-desc">
          Положите свой <code>.css</code> файл в папку тем и выберите его в списке. Файл подключается в{' '}
          <code>&lt;style id=&quot;rc-user-theme&quot;&gt;</code> и перекрывает переменные активной темы.
        </div>
        {themesDir && <div className="css-path">{themesDir}</div>}

        <div className="css-controls">
          <select
            className="select"
            value={customCssName}
            aria-label="Файл пользовательской темы"
            onChange={(event) => onSelectCss(event.target.value)}
          >
            <option value="">Не использовать пользовательский CSS</option>
            {cssFiles.map((file) => (
              <option key={file} value={file}>
                {file}
              </option>
            ))}
          </select>
          <button type="button" className="btn" onClick={onOpenFolder}>
            <FolderIcon size={15} />
            Открыть папку тем
          </button>
          <button type="button" className="btn primary" onClick={onReloadCss}>
            <RefreshIcon size={15} />
            Перезагрузить CSS
          </button>
          <button
            type="button"
            className="icon-btn"
            title="Обновить список файлов"
            aria-label="Обновить список файлов тем"
            onClick={onRefreshThemes}
          >
            <RefreshIcon size={16} />
          </button>
        </div>

        {cssError ? (
          <div className="css-status err">{cssError}</div>
        ) : cssApplied ? (
          <div className="css-status ok">Применён пользовательский файл: {cssApplied}</div>
        ) : (
          <div className="css-status">
            Пользовательский CSS не применён. В папке тем уже лежит файл <code>example-custom.css</code> — попробуйте выбрать его.
          </div>
        )}
      </section>
    </div>
  );
}
