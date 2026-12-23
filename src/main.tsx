import {
    useCallback,
    useEffect,
    useLayoutEffect,
    useMemo,
    useRef,
    useState,
} from 'react';
import { createRoot } from 'react-dom/client';
import { flushSync } from 'react-dom';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { Star, Volume2, VolumeX } from 'lucide-react';
import { UpdatePrompt } from './update-prompt';
import { AccentPicker } from './accent';
import { DirectConnect } from './direct-connect';
import { PairedDevices, usePairedPreferences } from './paired-devices';
import { BackgroundReceiving } from './background-receiving';
import { useReceiveSound } from './receive-sound';
import {
    DeviceCode,
    IncomingOffer,
    ReceiveProgress,
    SendTransfer,
    TransferHistory,
    ReceivedFileActions,
    isAndroid,
    isWindows,
    type Notice,
    type ResendDraft,
    type TransferSnapshot,
} from './transfers';
import './style.css';

type Device = {
    id: string;
    name: string;
    platform: string;
    is_laptop?: boolean;
    transfer_port?: number;
    transfer_fingerprint?: string;
    transfer_batch?: boolean;
};
type Snapshot = {
    local: Device | null;
    active: boolean;
    error: string | null;
    peers: (Device & { address: string; via_vpn?: boolean })[];
};

function sameProgress(a: TransferSnapshot['sending'], b: TransferSnapshot['sending']) {
    return a === b || Boolean(a && b && a.id === b.id && a.bytes === b.bytes &&
        a.started === b.started && a.reconnecting === b.reconnecting &&
        a.bytes_per_second === b.bytes_per_second && a.remaining_seconds === b.remaining_seconds);
}

function useAirpeer() {
    const [data, setData] = useState<Snapshot | null>(null);
    const [problem, setProblem] = useState('');
    const [transfers, setTransfers] = useState<TransferSnapshot | null>(null);
    useEffect(() => {
        if (!isTauri()) {
            setProblem(
                'Open the Airpeer desktop app to discover devices on your network.',
            );
            return;
        }
        let closed = false;
        let pending = false;
        let previousSnapshot = '';
        let timer: ReturnType<typeof setTimeout>;
        async function refresh() {
            if (pending || document.hidden) return;
            pending = true;
            try {
                const snapshot = await invoke<Snapshot>('discovery_snapshot');
                if (!closed) {
                    const serialized = JSON.stringify(snapshot);
                    if (serialized !== previousSnapshot) {
                        previousSnapshot = serialized;
                        setData(snapshot);
                    }
                    setProblem('');
                }
            } catch (err) {
                if (!closed) {
                    previousSnapshot = '';
                    setProblem(
                        `Cannot read discovery status. Retrying. ${String(err)}`,
                    );
                    setData(null);
                }
            } finally {
                pending = false;
                if (!closed && !document.hidden) timer = setTimeout(refresh, 2000);
            }
        }
        function visibilityChanged() {
            clearTimeout(timer);
            void refresh();
        }
        document.addEventListener('visibilitychange', visibilityChanged);
        void refresh();
        return () => {
            closed = true;
            document.removeEventListener('visibilitychange', visibilityChanged);
            clearTimeout(timer);
        };
    }, []);
    useEffect(() => {
        if (!isTauri()) return;
        let closed = false;
        let pending = false;
        let timer: ReturnType<typeof setTimeout>;
        async function refresh() {
            if (pending || closed) return;
            pending = true;
            const snapshot = await invoke<TransferSnapshot>('transfer_snapshot').catch(() => null);
            pending = false;
            if (!closed) {
                setTransfers(current => {
                    if (current && snapshot && current.history_revision === snapshot.history_revision &&
                        sameProgress(current.receiving, snapshot.receiving) &&
                        sameProgress(current.sending, snapshot.sending) &&
                        current.code === snapshot.code && current.error === snapshot.error &&
                        current.offer?.id === snapshot.offer?.id && current.notice?.id === snapshot.notice?.id) {
                        return current;
                    }
                    return snapshot;
                });
                const interval = document.hidden ? 3000 : snapshot?.receiving || snapshot?.sending ? 300 : 900;
                timer = setTimeout(refresh, interval);
            }
        }
        function visibilityChanged() {
            clearTimeout(timer);
            void refresh();
        }
        document.addEventListener('visibilitychange', visibilityChanged);
        if (isAndroid) window.addEventListener('focus', visibilityChanged);
        void refresh();
        return () => {
            closed = true;
            document.removeEventListener('visibilitychange', visibilityChanged);
            if (isAndroid) window.removeEventListener('focus', visibilityChanged);
            clearTimeout(timer);
        };
    }, []);
    const rememberCode = (code: string) =>
        setTransfers((current) => current && { ...current, code });
    return {
        data,
        transfers,
        rememberCode,
        problem: problem || data?.error || '',
    };
}

function Symbol({
    name,
    className = '',
}: {
    name: string;
    className?: string;
}) {
    return (
        <span className={`symbol ${className}`} aria-hidden="true">
            {name}
        </span>
    );
}

function deviceIcon(device?: Device | null) {
    if (device?.platform === 'android' || device?.platform === 'ios') return '\uE32C';
    return device?.is_laptop ? '\uE31E' : 'desktop_windows';
}

function displayDeviceName(name: string) {
    return name.replace(/^./u, letter => letter.toUpperCase());
}

const views = [
    { id: 'devices', label: 'Devices', title: 'Device discovery' },
    { id: 'history', label: 'History', title: 'Transfer history' },
    { id: 'settings', label: 'Settings', title: 'Settings' },
] as const;

function App() {
    const { data, transfers, rememberCode, problem } = useAirpeer();
    const [selected, setSelected] = useState<(Pick<Device, 'id' | 'name' | 'transfer_batch'> & { nickname?: string; files?: ResendDraft['files'] }) | null>(null);
    const [resending, setResending] = useState(false);
    const resendPending = useRef(false);
    const [sharedCount, setSharedCount] = useState(0);
    const sharedRequest = useRef(0);
    const refreshSharedFiles = useCallback(() => {
        if (document.hidden) return;
        const request = ++sharedRequest.current;
        void invoke<number>('shared_file_count').then(
            count => { if (request === sharedRequest.current) setSharedCount(count); },
            console.warn,
        );
    }, []);
    useEffect(() => {
        if ((!isAndroid && !isWindows) || !isTauri()) return;
        const listener = isWindows ? listen('airpeer-explorer-files', refreshSharedFiles) : null;
        if (listener) void listener.then(refreshSharedFiles, error => {
            console.warn(error);
            refreshSharedFiles();
        });
        else refreshSharedFiles();
        window.addEventListener('focus', refreshSharedFiles);
        document.addEventListener('visibilitychange', refreshSharedFiles);
        return () => {
            sharedRequest.current++;
            window.removeEventListener('focus', refreshSharedFiles);
            document.removeEventListener('visibilitychange', refreshSharedFiles);
            if (listener) void listener.then(unlisten => unlisten(), () => undefined);
        };
    }, [refreshSharedFiles]);
    const [view, setView] = useState<(typeof views)[number]['id']>('devices');
    const [historyVisited, setHistoryVisited] = useState(false);
    const requestedView = useRef(view);
    const [sentCount, setSentCount] = useState(0);
    const [toast, setToast] = useState<(Notice & { id: number }) | null>(null);
    const lastNotice = useRef<string | null>(null);
    const toastId = useRef(0);
    const [theme, setTheme] = useState<'dark' | 'light'>(() => {
        try {
            return localStorage.getItem('airmesh-theme') === 'light'
                ? 'light'
                : 'dark';
        } catch {
            return 'dark';
        }
    });
    const requestedTheme = useRef(theme);

    useLayoutEffect(() => {
        document.documentElement.dataset.theme = theme;
    }, [theme]);

    useEffect(() => {
        try {
            localStorage.setItem('airmesh-theme', theme);
        } catch {
            /* Session theme still applies. */
        }
        if (isTauri() && !isAndroid)
            void getCurrentWindow()
                .setTheme(theme)
                .catch(() => {
                    // Native window theming is optional on the desktop platform.
                });
    }, [theme]);

    function selectTheme(next: typeof theme, button: HTMLButtonElement) {
        if (next === requestedTheme.current) return;
        requestedTheme.current = next;
        if (!document.startViewTransition || matchMedia('(prefers-reduced-motion: reduce)').matches) {
            setTheme(next);
            return;
        }
        const { left, top, width, height } = button.getBoundingClientRect();
        document.documentElement.style.setProperty('--theme-origin', `${left + width / 2}px ${top + height / 2}px`);
        document.startViewTransition(() => {
            if (next === requestedTheme.current) flushSync(() => setTheme(next));
        });
    }

    async function resend(historyId: string, batch = false) {
        if (resendPending.current || selected || transfers?.sending) return;
        resendPending.current = true;
        setResending(true);
        try {
            const draft = await invoke<ResendDraft>('stage_history_send', { historyId, batch });
            setSelected(draft);
            if (draft.missing) {
                notify({ text: 'Some original files are unavailable. Review the files that were added.' });
            }
        } catch (error) {
            notify({ text: String(error), error: true });
        } finally {
            resendPending.current = false;
            setResending(false);
        }
    }

    function selectView(next: typeof view) {
        if (next === requestedView.current) return;
        const forward = views.findIndex(item => item.id === next) > views.findIndex(item => item.id === requestedView.current);
        requestedView.current = next;
        if (next === 'history') setHistoryVisited(true);
        if (!document.startViewTransition || matchMedia('(prefers-reduced-motion: reduce)').matches ||
            !CSS.supports('selector(:active-view-transition-type(airpeer-view))')) {
            setView(next);
            return;
        }
        document.startViewTransition({
            types: ['airpeer-view', forward ? 'forward' : 'back'],
            update: () => {
                if (next === requestedView.current) flushSync(() => setView(next));
            },
        });
    }

    const notify = useCallback((notice: Notice) => {
        const id = ++toastId.current;
        setToast({ ...notice, id });
    }, []);
    async function clearExplorerFiles() {
        try {
            await invoke('clear_explorer_files');
            refreshSharedFiles();
        } catch (error) {
            notify({ text: String(error), error: true });
        }
    }
    const dismiss = useCallback((id: number) => {
        setToast((current) => (current?.id === id ? null : current));
    }, []);
    const incomingNotice = transfers?.notice;
    const historyRevision = transfers?.history_revision ?? 0;
    const { enabled: soundEnabled, play: playReceiveSound, toggle: toggleReceiveSound } = useReceiveSound();
    useEffect(() => {
        if (incomingNotice && incomingNotice.id !== lastNotice.current) {
            lastNotice.current = incomingNotice.id;
            notify(incomingNotice);
            if (incomingNotice.receive_complete) void playReceiveSound();
        }
    }, [incomingNotice, notify, playReceiveSound]);

    const pairedPreferences = usePairedPreferences();
    const active = Boolean(data?.active && !problem);
    const peers = useMemo(() => (data?.peers ?? []).map(peer => {
        const preference = pairedPreferences.preferences[peer.id];
        const paired = preference?.fingerprint && preference.fingerprint === peer.transfer_fingerprint;
        return { ...peer, nickname: paired ? preference.nickname : undefined, favorite: Boolean(paired && preference.favorite) };
    }).sort((first, second) => Number(second.favorite) - Number(first.favorite)), [data?.peers, pairedPreferences.preferences]);
    const status = problem ? 'Unavailable' : active ? 'Listening' : 'Starting';
    const local = data?.local;
    return (
        <div className="shell" data-platform={isAndroid ? "android" : undefined}>
            <header className="toolbar">
                <div className="brand">
                    <svg className="brand-mark" viewBox="0 0 256 256" width="39" height="39" aria-hidden="true">
                        <path d="m51 178 77-127 77 127Z" stroke="currentColor" fill="none" strokeWidth="12" />
                        <g fill="currentColor">
                            <circle cx="51" cy="178" r="16" />
                            <circle cx="128" cy="51" r="16" />
                            <circle cx="205" cy="178" r="16" />
                        </g>
                    </svg>
                    Airpeer
                </div>
                <div className="appearance">
                    <button type="button" className="transfer-button subtle"
                        aria-label="Receive completion sound" aria-pressed={soundEnabled}
                        title={soundEnabled ? 'Mute receive sound' : 'Unmute receive sound'}
                        onClick={toggleReceiveSound}>
                        {soundEnabled ? <Volume2 size={20} aria-hidden="true" /> : <VolumeX size={20} aria-hidden="true" />}
                    </button>
                </div>
            </header>

            <main>
                <div className="heading">
                    <h1>{views.find(item => item.id === view)?.title}</h1>
                    {view === 'devices' && (
                        <p>
                            Find devices and share files on your local network.
                        </p>
                    )}
                </div>

                {sharedCount > 0 && (
                    <div>
                        <p role="status">{sharedCount} {sharedCount === 1 ? 'file' : 'files'} shared from {isWindows ? 'File Explorer' : 'Android'}. Choose a device or use Direct connection.</p>
                        {isWindows && <button className="transfer-button subtle" type="button" onClick={() => void clearExplorerFiles()}>
                            Clear shared files
                        </button>}
                    </div>
                )}
                <nav className="view-switch" aria-label="Airpeer views">
                    {views.map(({ id, label }) => (
                        <button type="button" key={id} aria-current={view === id ? 'page' : undefined}
                            onClick={() => selectView(id)}>{label}</button>
                    ))}
                </nav>
                <ReceiveProgress receiving={transfers?.receiving ?? null} notify={notify} />
                {historyVisited && (
                    <TransferHistory
                        visible={view === 'history'}
                        onResend={isAndroid ? undefined : resend}
                        resendDisabled={resending || Boolean(selected || transfers?.sending)}
                        notify={notify}
                        revision={`${historyRevision}:${sentCount}`}
                    />
                )}
                <div className="settings" hidden={view !== 'settings'}>
                    <section className="nearby settings-section" aria-labelledby="appearance-title">
                        <div className="section-head"><h2 id="appearance-title">Appearance</h2></div>
                <div className="appearance">
                    <AccentPicker />
                    <div
                        className="theme-control"
                        role="group"
                        aria-label="Appearance"
                    >
                        <button
                            type="button"
                            aria-label="Dark theme"
                            title="Dark theme"
                            aria-pressed={theme === 'dark'}
                            onClick={event => selectTheme('dark', event.currentTarget)}
                        >
                            <Symbol name="dark_mode" />
                        </button>
                        <button
                            type="button"
                            aria-label="Light theme"
                            title="Light theme"
                            aria-pressed={theme === 'light'}
                            onClick={event => selectTheme('light', event.currentTarget)}
                        >
                            <Symbol name="light_mode" />
                        </button>
                    </div>
                </div>
                    </section>
                </div>
                <div className="workspace" hidden={view !== 'devices'}>
                    <section className="identity" aria-labelledby="local-title">
                        <h2 id="local-title">This device</h2>
                        <div className="device-emblem">
                            <Symbol name={deviceIcon(local)} />
                        </div>
                        <div className="local-info">
                            <p className="device-name">
                                {local
                                    ? displayDeviceName(local.name)
                                    : problem ? 'Identity unavailable' : 'Loading identity…'}
                            </p>
                            {local && (
                                <p className="platform">{local.platform}</p>
                            )}
                        </div>
                        <div className="identity-actions">
                            {local?.transfer_port && (
                                <DeviceCode
                                    code={transfers?.code ?? null}
                                    setCode={rememberCode}
                                    notify={notify}
                                />
                            )}
                            {local?.transfer_port && <PairedDevices {...pairedPreferences} />}
                            {local?.transfer_port && !resending && <DirectConnect connect={setSelected} />}
                            {isAndroid && local?.transfer_port && <BackgroundReceiving notify={notify} />}
                        </div>
                        {transfers?.error && (
                            <p className="transfer-error" role="status">
                                {transfers.error}
                            </p>
                        )}
                    </section>

                    <section className="nearby" aria-labelledby="nearby-title">
                        <div className="section-head">
                            <h2 id="nearby-title">
                                Nearby devices{' '}
                                {active && (
                                    <span className="count" aria-hidden="true">
                                        {peers.length}
                                    </span>
                                )}
                            </h2>
                            <span
                                className={`status ${active ? 'live' : problem ? 'issue' : ''}`}
                                role="status"
                            >
                                <Symbol
                                    name={
                                        active
                                            ? 'wifi'
                                            : problem
                                              ? 'error'
                                              : 'podcasts'
                                    }
                                />
                                {status}
                            </span>
                        </div>
                        <span
                            className="sr-only"
                            role="status"
                            aria-atomic="true"
                        >
                            {active ? `${peers.length} nearby devices` : ''}
                        </span>

                        {active && peers.length > 0 ? (
                            <ul
                                className="peer-list"
                                aria-label="Discovered devices"
                            >
                                {peers.map((peer) => (
                                    <li key={peer.id} className="peer">
                                        <span className="peer-icon">
                                            <Symbol name={deviceIcon(peer)} />
                                        </span>
                                        <div className="peer-info">
                                            <strong className="peer-name">
                                                {peer.favorite && <Star size={15} fill="currentColor" aria-label="Favorite" />}
                                                <span>{displayDeviceName(peer.nickname || peer.name)}</span>
                                            </strong>
                                            <span className="platform">
                                                {peer.platform}{peer.via_vpn && ' · VPN'}
                                            </span>
                                            <code className="address">
                                                {peer.address}
                                            </code>
                                        </div>
                                        {peer.transfer_port &&
                                        peer.transfer_fingerprint ? (
                                            <button
                                                className="transfer-button subtle"
                                                type="button"
                                                disabled={resending || selected !== null}
                                                aria-label={`Send to ${displayDeviceName(peer.nickname || peer.name)}`}
                                                onClick={() =>
                                                    setSelected(peer)
                                                }
                                            >
                                                Send
                                            </button>
                                        ) : (
                                            <span className="transfer-size">
                                                Discovery only
                                            </span>
                                        )}
                                    </li>
                                ))}
                            </ul>
                        ) : (
                            <div
                                className={`empty ${problem ? 'error-state' : ''}`}
                                role="status"
                            >
                                <div className="radar" key={status}>
                                    <Symbol
                                        name={problem ? 'error' : 'radar'}
                                    />
                                </div>
                                <h3>
                                    {problem
                                        ? 'Discovery unavailable'
                                        : active
                                          ? 'Looking for nearby devices'
                                          : 'Starting discovery'}
                                </h3>
                                <p>
                                    {problem ||
                                        (active
                                            ? 'Open Airpeer on another device on this network.'
                                            : 'Preparing the local discovery service…')}
                                </p>
                            </div>
                        )}
                    </section>
                </div>
            </main>
            {isTauri() && <UpdatePrompt android={isAndroid} busy={Boolean(selected || transfers?.sending || transfers?.receiving || transfers?.offer)} />}
            {selected && (
                <SendTransfer
                    key={selected.id}
                    peer={selected}
                    initialFiles={selected.files}
                    sharedCount={sharedCount}
                    onSharedUsed={refreshSharedFiles}
                    ownCode={transfers?.code ?? null}
                    progress={transfers?.sending ?? null}
                    close={() => setSelected(null)}
                    onSent={() => setSentCount((count) => count + 1)}
                    notify={notify}
                />
            )}
            {transfers?.offer && (
                <IncomingOffer
                    key={transfers.offer.id}
                    offer={transfers.offer}
                    notify={notify}
                />
            )}
            {toast && (
                <div className="toast-region" aria-label="Notifications">
                    <Toast key={toast.id} toast={toast} dismiss={dismiss} notify={notify} />
                </div>
            )}
        </div>
    );
}

function Toast({
    toast,
    dismiss,
    notify,
}: {
    toast: Notice & { id: number };
    dismiss: (id: number) => void;
    notify: (notice: Notice) => void;
}) {
    const [paused, setPaused] = useState(false);
    useEffect(() => {
        if (paused) return;
        const timer = setTimeout(
            () => dismiss(toast.id),
            toast.error || toast.history_id ? 9500 : 5500,
        );
        return () => clearTimeout(timer);
    }, [dismiss, paused, toast.id, toast.error, toast.history_id]);
    return (
        <div
            className={`toast ${toast.error ? 'toast-error' : ''}`}
            onMouseEnter={() => setPaused(true)}
            onMouseLeave={() => setPaused(false)}
            onFocus={() => setPaused(true)}
            onBlur={() => setPaused(false)}
        >
            <Symbol name={toast.error ? 'error' : 'check'} />
            <p role={toast.error ? 'alert' : 'status'}>{toast.text}</p>
            {toast.history_id && <ReceivedFileActions historyId={toast.history_id} notify={notify} labeled />}
            <button
                type="button"
                onClick={() => dismiss(toast.id)}
                aria-label="Dismiss notification"
            >
                Dismiss
            </button>
        </div>
    );
}

createRoot(document.getElementById('root')!).render(<App />);
