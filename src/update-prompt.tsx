import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';

export function UpdatePrompt({ busy }: { busy: boolean }) {
    const [version, setVersion] = useState<string | null>(null);
    const [installing, setInstalling] = useState(false);
    const [error, setError] = useState('');

    useEffect(() => {
        let closed = false;
        let timer: ReturnType<typeof setTimeout>;
        async function check() {
            try {
                const next = await invoke<string | null>('check_update');
                if (!closed && next) setVersion(next);
            } catch (cause) {
                console.warn('AirMesh update check failed', String(cause));
            } finally {
                if (!closed) timer = setTimeout(check, 30 * 60_000);
            }
        }
        timer = setTimeout(check, 5000);
        return () => { closed = true; clearTimeout(timer); };
    }, []);

    if (!version || (busy && !installing)) return null;
    function later() {
        if (installing) return;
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
    return <Dialog titleId="update-title" onDismiss={later}>
        <h2 id="update-title">Update ready</h2>
        <p>AirMesh {version} has been downloaded and verified. Close AirMesh to install it. The new version will be ready the next time you open the app.</p>
        {error && <p className="transfer-error" role="alert">{error}</p>}
        <div className="dialog-actions">
            <button type="button" className="transfer-button subtle" disabled={installing} onClick={later}>Later</button>
            <button type="button" className="transfer-button" disabled={installing || busy} onClick={install}>{installing ? 'Closing…' : 'Close and update'}</button>
        </div>
    </Dialog>;
}
