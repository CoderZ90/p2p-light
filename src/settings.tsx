import { AccentPicker } from './accent';

export type Theme = 'dark' | 'light';

export function Settings({ visible, theme, selectTheme }: {
    visible: boolean;
    theme: Theme;
    selectTheme: (theme: Theme, button: HTMLButtonElement) => void;
}) {
    return (
        <div className="settings" hidden={!visible}>
            <section className="nearby settings-section" aria-labelledby="appearance-title">
                <div className="section-head"><h2 id="appearance-title">Appearance</h2></div>
                <div className="settings-row">
                    <span id="theme-label">Theme</span>
                    <div className="theme-control" role="group" aria-labelledby="theme-label">
                        {([['dark', 'Dark'], ['light', 'Light']] as const).map(([value, label]) => (
                            <button key={value} type="button" aria-label={label + ' theme'} aria-pressed={theme === value}
                                onClick={event => selectTheme(value, event.currentTarget)}>{label}</button>
                        ))}
                    </div>
                </div>
                <AccentPicker visible />
            </section>
        </div>
    );
}
