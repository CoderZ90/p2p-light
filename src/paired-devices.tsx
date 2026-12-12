import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';

type Pairing = { id: string; name: string; send: boolean; receive: boolean; fingerprint?: string };
type Preference = { nickname?: string; favorite?: boolean; fingerprint?: string };
type Preferences = Record<string, Preference>;
const preferenceKey = 'airpeer-paired-device-preferences';

export function PairedDevices() {
    const [open, setOpen] = useState(false);
    return (
        <>
            <button type="button" className="transfer-button device-id" aria-haspopup="dialog"
                onClick={() => setOpen(true)}>Paired devices</button>
            {open && <Pairings close={() => setOpen(false)} />}
        </>
    );
}

function Pairings({ close }: { close: () => void }) {
    const [devices, setDevices] = useState<Pairing[] | null>(null);
    const [forgetting, setForgetting] = useState<string | null>(null);
    const [error, setError] = useState('');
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
            <p>Forget a device to require a new code for its future transfers.</p>
            {devices?.length === 0 && <p>No paired devices yet.</p>}
            {!devices && !error && <p role="status">Loading pairings…</p>}
            {devices && devices.length > 0 && <ul className="pairings-list">
                {devices.map(device => {
                    const name = device.name || `Device ${device.id.slice(0, 8)}`;
                    return (
                        <li key={device.id}>
                            <div><strong>{name}</strong>
                                <p>{device.send && device.receive ? 'Sending and receiving' : device.send ? 'Sending' : 'Receiving'}</p>
                            </div>
                            <button type="button" className="transfer-button subtle" disabled={forgetting !== null}
                                aria-label={`Forget ${name}`} onClick={() => void forget(device.id)}>Forget</button>
                        </li>
                    );
                })}
            </ul>}
            {error && <p role="alert" className="transfer-error">{error}</p>}
            <div className="dialog-actions"><button type="button" className="transfer-button" data-dialog-dismiss>Done</button></div>
        </Dialog>
    );
}
