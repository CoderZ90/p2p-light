import { useEffect, useState } from 'react';
import { Star } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';

type Pairing = { id: string; name: string; send: boolean; receive: boolean; fingerprint?: string };
type Preference = { nickname?: string; favorite?: boolean; fingerprint?: string };
type Preferences = Record<string, Preference>;
const preferenceKey = 'airpeer-paired-device-preferences';

export function usePairedPreferences() {
    const [preferences, setPreferences] = useState<Preferences>(() => {
        try {
            const saved: unknown = JSON.parse(localStorage.getItem(preferenceKey) ?? '{}');
            if (saved && typeof saved === 'object' && !Array.isArray(saved)) return saved as Preferences;
        } catch { /* Use defaults if storage is unavailable. */ }
        return {};
    });
    useEffect(() => {
        try { localStorage.setItem(preferenceKey, JSON.stringify(preferences)); }
        catch { /* Keep the preferences for this session. */ }
    }, [preferences]);
    function change(id: string, preference?: Preference) {
        setPreferences(current => {
            const next = { ...current };
            if (preference?.favorite || preference?.nickname) next[id] = preference;
            else delete next[id];
            return next;
        });
    }
    return { preferences, change };
}

export function PairedDevices({ preferences, change }: ReturnType<typeof usePairedPreferences>) {
    const [open, setOpen] = useState(false);
    return (
        <>
            <button type="button" className="transfer-button device-id" aria-haspopup="dialog"
                onClick={() => setOpen(true)}>Paired devices</button>
            {open && <Pairings close={() => setOpen(false)} preferences={preferences} change={change} />}
        </>
    );
}

function Pairings({ close, preferences, change }: ReturnType<typeof usePairedPreferences> & { close: () => void }) {
    const [devices, setDevices] = useState<Pairing[] | null>(null);
    const [forgetting, setForgetting] = useState<string | null>(null);
    const [error, setError] = useState('');
    const [editing, setEditing] = useState<string>();
    const [nickname, setNickname] = useState('');
    useEffect(() => {
        let active = true;
        invoke<Pairing[]>('paired_devices').then(
            paired => { if (active) setDevices(paired); },
            failure => { if (active) setError(String(failure)); },
        );
        return () => { active = false; };
    }, []);

    async function forget(peerId: string) {
        setForgetting(peerId);
        setError('');
        try {
            await invoke('forget_device', { peerId });
            change(peerId);
            setDevices(current => current?.filter(device => device.id !== peerId) ?? []);
        } catch (failure) {
            setError(String(failure));
        } finally {
            setForgetting(null);
        }
    }

    return (
        <Dialog titleId="pairings-title" onDismiss={close}>
            <h2 id="pairings-title">Paired devices</h2>
            <p>Nicknames and favorites are saved on this device.</p>
            {devices?.length === 0 && <p>No paired devices yet.</p>}
            {!devices && !error && <p role="status">Loading pairings…</p>}
            {devices && devices.length > 0 && <ul className="pairings-list">
                {devices.map(device => {
                    const name = device.name || `Device ${device.id.slice(0, 8)}`;
                    const saved = preferences[device.id];
                    const preference = saved?.fingerprint === device.fingerprint || !saved?.fingerprint ? saved : undefined;
                    const label = preference?.nickname || name;
                    return (
                        <li key={device.id}>
                            <div><strong>{label}</strong>
                                {label !== name && <p>{name}</p>}
                                <p>{device.send && device.receive ? 'Sending and receiving' : device.send ? 'Sending' : 'Receiving'}</p>
                            </div>
                            <div className="paired-actions">
                                {device.fingerprint && <button type="button" className="transfer-button subtle"
                                    aria-label={`Favorite ${label}`} aria-pressed={Boolean(preference?.favorite)}
                                    onClick={() => change(device.id, { ...preference, favorite: !preference?.favorite, fingerprint: device.fingerprint })}>
                                    <Star size={18} fill={preference?.favorite ? 'currentColor' : 'none'} aria-hidden="true" />
                                </button>}
                                <button type="button" className="transfer-button subtle" aria-expanded={editing === device.id}
                                    onClick={() => {
                                        setEditing(editing === device.id ? undefined : device.id);
                                        setNickname(preference?.nickname ?? '');
                                    }}>Nickname</button>
                                <button type="button" className="transfer-button subtle" disabled={forgetting !== null}
                                    aria-label={`Forget ${label}`} onClick={() => void forget(device.id)}>Forget</button>
                            </div>
                            {editing === device.id && <form className="paired-nickname vpn-fields" onSubmit={event => {
                                event.preventDefault();
                                change(device.id, { ...preference, nickname: nickname.trim(), fingerprint: device.fingerprint });
                                setEditing(undefined);
                            }}>
                                <label>Nickname for {name}<input value={nickname} maxLength={48}
                                    placeholder={name} onChange={event => setNickname(event.currentTarget.value)} /></label>
                                <button type="submit" className="transfer-button">Save nickname</button>
                            </form>}
                        </li>
                    );
                })}
            </ul>}
            {error && <p role="alert" className="transfer-error">{error}</p>}
            <div className="dialog-actions"><button type="button" className="transfer-button" data-dialog-dismiss>Done</button></div>
        </Dialog>
    );
}
