import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Dialog } from './dialog';

export function UpdatePrompt({ busy, android }: { busy: boolean; android: boolean }) {
    const [version, setVersion] = useState<string | null>(null);
    const [installing, setInstalling] = useState(false);
    const [error, setError] = useState('');
    const closing = useRef(false);
    const busyRef = useRef(busy);
    busyRef.current = busy;

    useEffect(() => {
        let mounted = true;
        if (android) {
            let checking = false;
            async function checkOnReturn() {
                if (document.hidden || checking || closing.current) return;
                checking = true;
                try {
                    const next = await invoke<string | null>('check_update');
                    if (mounted && next) {
                        closing.current = true;
                        setVersion(next);
                    }
                } catch (cause) {
                    console.warn('Airpeer update check failed', String(cause));
                } finally { checking = false; }
            }
            void checkOnReturn();
            document.addEventListener('visibilitychange', checkOnReturn);
            return () => {
                mounted = false;
                document.removeEventListener('visibilitychange', checkOnReturn);
            };
        }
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
                console.warn('Airpeer update check failed', String(cause));
            }
        });
        return () => {
            mounted = false;
            void registration.then(unlisten => unlisten());
        };
    }, [android]);

    if (!version || (android && busy && !installing)) return null;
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
            if (android) setInstalling(false);
        } catch (cause) {
            setError(String(cause));
            setInstalling(false);
        }
    }
    return <Dialog titleId="update-title" onDismiss={cancelClose} dismissDisabled={installing}>
        <h2 id="update-title">Update available</h2>
        <p>{android ? `Download Airpeer ${version}? Android will ask you to confirm installation.` :
            `Install Airpeer ${version} before closing? The new version will be ready the next time you open the app.`}</p>
        {busy && <p>Finish the current transfer to install the update.</p>}
        {error && <p className="transfer-error" role="alert">{error}</p>}
        <div className="dialog-actions">
            <button type="button" className="transfer-button subtle" disabled={installing} data-dialog-dismiss={android || undefined}
                onClick={android ? undefined : () => void getCurrentWindow().destroy().catch(cause => setError(String(cause)))}>{android ? 'Later' : 'Skip and close'}</button>
            <button type="button" className="transfer-button" disabled={installing || busy} onClick={install}>{installing ? 'Updating…' : android ? 'Install update' : 'Close and update'}</button>
        </div>
    </Dialog>;
}
