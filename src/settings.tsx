import { useEffect, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { Volume2, VolumeX } from 'lucide-react';
import { AccentPicker } from './accent';
import { BackgroundReceiving } from './background-receiving';
import { PairedDevices, usePairedPreferences } from './paired-devices';
import { duplicatePreferenceKey, isAndroid, rememberedDuplicateChoice, type DuplicateChoice, type Notice } from './transfers';

export type Theme = 'dark' | 'light' | 'monochrome';

export function useReceiveFolder() {
    const [folder, setFolder] = useState<string | null>(null);
    const [busy, setBusy] = useState(isTauri() && !isAndroid);
    const [error, setError] = useState('');

    useEffect(() => {
        if (!isTauri() || isAndroid) return;
        let active = true;
        void invoke<string | null>('saved_receive_folder').then(
            value => { if (active) setFolder(value); },
            failure => { if (active) setError(String(failure)); },
        ).finally(() => { if (active) setBusy(false); });
        return () => { active = false; };
    }, []);

    async function update(action: 'choose_receive_folder' | 'forget_receive_folder') {
        setBusy(true);
        setError('');
        try {
            if (action === 'choose_receive_folder') {
                const chosen = await invoke<string | null>(action);
                if (chosen !== null) setFolder(chosen);
            } else {
                await invoke(action);
                setFolder(null);
            }
        } catch (failure) {
            setError(String(failure));
        } finally {
            setBusy(false);
        }
    }

    return { folder, busy, error, update };
}

export function Settings({
    visible, theme, selectTheme, soundEnabled, toggleSound, receiveFolder, transferAvailable, pairedPreferences, notify,
}: {
    visible: boolean;
    theme: Theme;
    selectTheme: (theme: Theme, button: HTMLButtonElement) => void;
    soundEnabled: boolean;
    toggleSound: () => void;
    receiveFolder: ReturnType<typeof useReceiveFolder>;
    transferAvailable: boolean;
    pairedPreferences: ReturnType<typeof usePairedPreferences>;
    notify: (notice: Notice) => void;
}) {
    const [duplicates, setDuplicates] = useState(rememberedDuplicateChoice);
    const [duplicateError, setDuplicateError] = useState(false);

    function changeDuplicateChoice(choice: DuplicateChoice) {
        try {
            localStorage.setItem(duplicatePreferenceKey, choice);
            setDuplicates(choice);
            setDuplicateError(false);
        } catch {
            setDuplicateError(true);
        }
    }

    return (
        <div className="settings" hidden={!visible}>
            <section className="nearby settings-section" aria-labelledby="appearance-title">
                <div className="section-head"><h2 id="appearance-title">Appearance</h2></div>
                <div className="settings-row">
                    <span id="theme-label">Theme</span>
                    <div className="theme-control" role="group" aria-labelledby="theme-label">
                        {([['dark', 'Dark'], ['light', 'Light'], ['monochrome', 'Black & white']] as const).map(([value, label]) => (
                            <button key={value} type="button" aria-label={label + ' theme'} aria-pressed={theme === value}
                                onClick={event => selectTheme(value, event.currentTarget)}>{label}</button>
                        ))}
                    </div>
                </div>
                <AccentPicker visible={theme !== 'monochrome'} />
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
                <label className="settings-row">
                    <span>If a filename already exists</span>
                    <select value={duplicates} onChange={event => changeDuplicateChoice(event.currentTarget.value as DuplicateChoice)}>
                        {!isAndroid && <option value="choose">Choose a different location</option>}
                        <option value="keep">Keep both</option>
                        <option value="skip">Skip identical files</option>
                    </select>
                </label>
                {duplicateError && <p className="transfer-error" role="alert">Could not save the duplicate handling preference.</p>}
                {!isAndroid && isTauri() && (
                    <div className="settings-row">
                        <div>
                            <strong>Receive folder</strong>
                            <p className="receive-folder-path">{receiveFolder.folder ?? (receiveFolder.busy ? 'Loading…' : 'Choose a location for each transfer.')}</p>
                            {receiveFolder.error && <p className="transfer-error" role="alert">{receiveFolder.error}</p>}
                        </div>
                        <div className="settings-actions">
                            <button type="button" className="transfer-button subtle" disabled={receiveFolder.busy}
                                onClick={() => void receiveFolder.update('choose_receive_folder')}>{receiveFolder.folder ? 'Change folder' : 'Choose folder'}</button>
                            {receiveFolder.folder && <button type="button" className="transfer-button subtle" disabled={receiveFolder.busy}
                                onClick={() => void receiveFolder.update('forget_receive_folder')}>Forget saved folder</button>}
                        </div>
                    </div>
                )}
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
