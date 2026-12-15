import { useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Dialog } from './dialog';

export function UpdatePrompt({
    busy,
    android,
}: {
    busy: boolean;
    android: boolean;
}) {
    const [version, setVersion] = useState<string | null>(null);
    const [installing, setInstalling] = useState(false);
    const [error, setError] = useState('');
    const [desktopCheck, setDesktopCheck] = useState<
        'checking' | 'failed' | null
    >(null);
    const closing = useRef(false);
    const request = useRef(0);
    const busyRef = useRef(busy);
    busyRef.current = busy;

    const closeWindow = useCallback(async () => {
        request.current++;
        try {
            await getCurrentWindow().destroy();
        } catch (cause) {
            setError(String(cause));
            setDesktopCheck('failed');
        }
    }, []);

    const checkOnClose = useCallback(
        async (retry = false) => {
            const attempt = ++request.current;
            closing.current = true;
            setError('');
            setDesktopCheck(retry ? 'checking' : null);
            const feedback = window.setTimeout(() => {
                if (attempt === request.current) setDesktopCheck('checking');
            }, 350);
            try {
                const next = await invoke<string | null>('check_update');
                if (attempt !== request.current) return;
                if (next) {
                    setDesktopCheck(null);
                    setVersion(next);
                } else {
                    await closeWindow();
                }
            } catch (cause) {
                if (attempt !== request.current) return;
                console.warn('Airpeer update check failed', String(cause));
                setDesktopCheck('failed');
            } finally {
                window.clearTimeout(feedback);
            }
        },
        [closeWindow],
    );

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
                } finally {
                    checking = false;
                }
            }
            void checkOnReturn();
            document.addEventListener('visibilitychange', checkOnReturn);
            return () => {
                mounted = false;
                document.removeEventListener('visibilitychange', checkOnReturn);
            };
        }
        const registration = getCurrentWindow().onCloseRequested((event) => {
            if (!mounted || closing.current) {
                event.preventDefault();
                return;
            }
            if (busyRef.current) return; // Honor normal quit during a transfer.
            event.preventDefault();
            void checkOnClose();
        });
        return () => {
            mounted = false;
            request.current++;
            closing.current = false;
            void registration.then((unlisten) => unlisten());
        };
    }, [android, checkOnClose]);

    function cancelClose() {
        if (installing) return;
        closing.current = false;
        setVersion(null);
        setError('');
        setDesktopCheck(null);
    }
    if (!version && desktopCheck) {
        const checking = desktopCheck === 'checking';
        return (
            <Dialog
                titleId="update-title"
                onDismiss={cancelClose}
                implicitDismiss={!checking}
            >
                <h2 id="update-title">
                    {checking
                        ? 'Checking for updates'
                        : 'Couldn’t check for updates'}
                </h2>
                <p role="status">
                    {checking
                        ? 'Looking for a newer version of Airpeer…'
                        : 'Try checking again, or close Airpeer.'}
                </p>
                {error && (
                    <p className="transfer-error" role="alert">
                        {error}
                    </p>
                )}
                <div className="dialog-actions">
                    <button
                        type="button"
                        className="transfer-button subtle"
                        onClick={() => void closeWindow()}
                    >
                        Close without updating
                    </button>
                    {!checking && (
                        <button
                            type="button"
                            className="transfer-button"
                            onClick={() => void checkOnClose(true)}
                        >
                            Try again
                        </button>
                    )}
                </div>
            </Dialog>
        );
    }
    if (!version || (android && busy && !installing)) return null;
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
    return (
        <Dialog
            titleId="update-title"
            onDismiss={cancelClose}
            dismissDisabled={installing}
        >
            <h2 id="update-title">Update available</h2>
            <p>
                {android
                    ? `Download Airpeer ${version}? Android will ask you to confirm installation.`
                    : `Install Airpeer ${version} before closing? The new version will be ready the next time you open the app.`}
            </p>
            {busy && <p>Finish the current transfer to install the update.</p>}
            {error && (
                <p className="transfer-error" role="alert">
                    {error}
                </p>
            )}
            <div className="dialog-actions">
                <button
                    type="button"
                    className="transfer-button subtle"
                    disabled={installing}
                    data-dialog-dismiss={android || undefined}
                    onClick={android ? undefined : () => void closeWindow()}
                >
                    {android ? 'Later' : 'Skip and close'}
                </button>
                <button
                    type="button"
                    className="transfer-button"
                    disabled={installing || busy}
                    onClick={install}
                >
                    {installing
                        ? 'Updating…'
                        : android
                          ? 'Install update'
                          : 'Close and update'}
                </button>
            </div>
        </Dialog>
    );
}
