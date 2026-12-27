import { BUILTIN_THEMES } from '../themes';
import { CheckIcon, FolderIcon, RefreshIcon } from './Icons';

interface ThemesViewProps {
  themeKey: string;
  onSelectTheme: (key: string) => void;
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

export function ThemesView({
  themeKey,
  onSelectTheme,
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
  return (
    <div className="view">
      <h1 className="view-title">Темы оформления</h1>
      <p className="view-sub">
        Встроенные палитры и пользовательские CSS-файлы применяются сразу, без перезапуска приложения.
      </p>

      <div className="section-heading">
        <span>Встроенные темы</span>
      </div>
      <div className="themes-grid">
        {BUILTIN_THEMES.map((theme) => {
          const active = theme.key === themeKey;
          return (
            <button
              key={theme.key}
              type="button"
              className={`theme-card${active ? ' active' : ''}`}
              onClick={() => onSelectTheme(theme.key)}
            >
              <div className="theme-card-top">
                <span className="theme-name">{theme.name}</span>
                {active && (
                  <span className="theme-check" title="Активная тема">
                    <CheckIcon size={16} />
                  </span>
                )}
              </div>
              <div className="theme-swatches">
                {theme.swatches.map((color) => (
                  <span key={color} className="swatch" style={{ background: color }} />
                ))}
              </div>
              <span className="theme-desc">{theme.description}</span>
            </button>
          );
        })}
      </div>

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
