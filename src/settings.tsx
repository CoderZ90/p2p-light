import { Volume2, VolumeX } from 'lucide-react';
import { AccentPicker } from './accent';

import { PairedDevices, usePairedPreferences } from './paired-devices';
import { BackgroundReceiving } from './background-receiving';
import { isAndroid, type Notice } from './transfers';
export type Theme = 'dark' | 'light';

export function Settings({ visible, theme, selectTheme, soundEnabled, toggleSound, transferAvailable, pairedPreferences, notify }: {
    visible: boolean;
    theme: Theme;
    soundEnabled: boolean;
    toggleSound: () => void;
    transferAvailable: boolean;
    pairedPreferences: ReturnType<typeof usePairedPreferences>;
    notify: (notice: Notice) => void;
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
            <section className="nearby settings-section" aria-labelledby="receiving-title">
                <div className="section-head"><h2 id="receiving-title">Receiving</h2></div>
                <div className="settings-row">
                    <span>Receive completion sound</span>
                    <button type="button" className="transfer-button subtle settings-toggle"
                        aria-label="Receive completion sound" aria-pressed={soundEnabled} onClick={toggleSound}>
                        {soundEnabled ? <Volume2 size={18} aria-hidden="true" /> : <VolumeX size={18} aria-hidden="true" />}
                        {soundEnabled ? 'On' : 'Off'}
                    </button>
                </div>
                {isAndroid && transferAvailable && visible && (
                    <div className="settings-row">
                        <p>Get notified about incoming transfers while Airpeer is in the background.</p>
                        <BackgroundReceiving notify={notify} />
                    </div>
                )}
            </section>
            {transferAvailable && visible && (
                <section className="nearby settings-section" aria-labelledby="pairing-title">
                    <div className="section-head"><h2 id="pairing-title">Pairing</h2></div>
                    <div className="settings-row">
                        <p>Manage nicknames, favorites, and trusted devices.</p>
                        <PairedDevices {...pairedPreferences} />
                    </div>
                </section>
            )}
        </div>
    );
}
