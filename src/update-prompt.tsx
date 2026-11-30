import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Dialog } from './dialog';

export function UpdatePrompt({ busy }: { busy: boolean }) {
    const [version, setVersion] = useState<string | null>(null);
    const [installing, setInstalling] = useState(false);
    const [error, setError] = useState('');
    const closing = useRef(false);
    const busyRef = useRef(busy);
    busyRef.current = busy;

    useEffect(() => {
        let mounted = true;
        const registration = getCurrentWindow().onCloseRequested(async event => {
            if (!mounted || closing.current) {
                event.preventDefault();
                return;
            }
            closing.current = true;
            if (busyRef.current) return; // Honor normal quit during a transfer.
            try {
                const next = await invoke<string | null>('check_update');
                if (mounted && next) {
                    event.preventDefault();
                    setVersion(next);
                }
            } catch (cause) {
                // With no reachable feed, let the original close request finish.
                console.warn('AirMesh update check failed', String(cause));
            }
        });
        return () => {
            mounted = false;
            void registration.then(unlisten => unlisten());
        };
    }, []);

    if (!version) return null;
    function cancelClose() {
        if (installing) return;
        closing.current = false;
        setVersion(null);
        setError('');
    }
    async function install() {
        if (installing || busy) return;
        setInstalling(true);
        setError('');
        try {
            await invoke('install_update', { version });
        } catch (cause) {
            setError(String(cause));
            setInstalling(false);
        }
    }
    return <Dialog titleId="update-title" onDismiss={cancelClose}>
        <h2 id="update-title">Update available</h2>
        <p>Install AirMesh {version} before closing? The new version will be ready the next time you open the app.</p>
        {busy && <p>Finish the current transfer to install the update.</p>}
        {error && <p className="transfer-error" role="alert">{error}</p>}
        <div className="dialog-actions">
            <button type="button" className="transfer-button subtle" disabled={installing} onClick={() => void getCurrentWindow().destroy().catch(cause => setError(String(cause)))}>Skip and close</button>
            <button type="button" className="transfer-button" disabled={installing || busy} onClick={install}>{installing ? 'Updating…' : 'Close and update'}</button>
        </div>
    </Dialog>;
}
