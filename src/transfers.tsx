import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Download, ExternalLink, FolderOpen } from 'lucide-react';
import { Dialog } from './dialog';
import { BatchResults, batchResults, delivered, type BatchFile, type FileOutcome } from './batch-results';

export const isAndroid = /Android/i.test(navigator.userAgent);
export const isWindows = /Windows/i.test(navigator.userAgent);

type FileInfo = { filename: string; size: number };
type Offer = { files: FileInfo[]; id: string; sender: string; filename: string; size: number; sender_verified: boolean; can_remember: boolean };
export type Notice = { text: string; error?: boolean; history_id?: string | null; receive_complete?: boolean };
type Notify = (notice: Notice) => void;
type Progress = {
    id: string; filename: string; peer: string; size: number; bytes: number;
    bytes_per_second: number | null; remaining_seconds: number | null; started: boolean;
    reconnecting?: boolean;
};
export type TransferSnapshot = {
    code: string | null;
    error: string | null;
    offer: Offer | null;
    receiving: Progress | null;
    sending: Progress | null;
    notice: (Notice & { id: string }) | null;
    history_revision: number;
};

export function DeviceCode({
    code,
    notify,
    setCode,
}: {
    code: string | null;
    notify: Notify;
    setCode: (code: string) => void;
}) {
    const digits = useRef<HTMLDivElement>(null);
    const [generating, setGenerating] = useState(false);
    const [open, setOpen] = useState(false);
    const [feedback, setFeedback] = useState<Notice | null>(null);

    async function generate() {
        setGenerating(true);
        setFeedback(null);
        try {
            setCode(await invoke<string>('share_device_code'));
        } catch (error) {
            setFeedback({ text: String(error), error: true });
        } finally {
            setGenerating(false);
        }
    }

    async function copy() {
        if (!code) return;
        try {
            await navigator.clipboard.writeText(code);
            setFeedback({ text: 'Code copied.' });
        } catch {
            const selection = window.getSelection();
            if (selection && digits.current) {
                const range = document.createRange();
                range.selectNodeContents(digits.current);
                selection.removeAllRanges();
                selection.addRange(range);
            }
            setFeedback({
                text: 'Could not copy automatically. You can copy the selected digits.',
                error: true,
            });
        }
    }

    function launch() {
        setOpen(true);
        setFeedback(null);
        if (!generating) void generate();
    }

    function dismiss() {
        setOpen(false);
        if (feedback?.error) notify(feedback);
    }

    return (
        <>
            <button
                type="button"
                className="transfer-button device-id"
                aria-haspopup="dialog"
                onClick={launch}
            >
                Device ID
            </button>
            {open && (
                <Dialog titleId="device-code-title" onDismiss={dismiss}>
                    <h2 id="device-code-title">Device ID</h2>
                    <p>
                        Share this code with the sender. It expires after 10
                        minutes.
                    </p>
                    {code && (
                        <div
                            ref={digits}
                            className="code-digits"
                            role="img"
                            aria-label={`Device code ${code.split('').join(' ')}`}
                        >
                            {code.split('').map((digit, index) => (
                                <span
                                    key={index}
                                    className="code-digit"
                                    aria-hidden="true"
                                >
                                    {digit}
                                </span>
                            ))}
                        </div>
                    )}
                    {feedback && (
                        <p
                            className={feedback.error ? 'transfer-error' : ''}
                            role={feedback.error ? 'alert' : 'status'}
                        >
                            {feedback.text}
                        </p>
                    )}
                    <div className="dialog-actions">
                        <button
                            type="button"
                            className="transfer-button subtle"
                            autoFocus
                            data-dialog-dismiss
                        >
                            Done
                        </button>
                        {code ? (
                            <button
                                type="button"
                                className="transfer-button"
                                onClick={() => void copy()}
                            >
                                Copy code
                            </button>
                        ) : (
                            <button
                                type="button"
                                className="transfer-button"
                                disabled={generating}
                                onClick={() => void generate()}
                            >
                                {generating ? 'Generating…' : 'Generate code'}
                            </button>
                        )}
                    </div>
                </Dialog>
            )}
        </>
    );
}

function fileSize(bytes: number) {
    if (bytes < 1024) return `${bytes} B`;
    const units = ['KiB', 'MiB', 'GiB', 'TiB'];
    const level = Math.min(
        Math.floor(Math.log(bytes) / Math.log(1024)),
        units.length,
    );
    return `${(bytes / 1024 ** level).toLocaleString(undefined, { maximumFractionDigits: 1 })} ${units[level - 1]}`;
}

function remainingLabel(seconds: number) {
    if (seconds < 60) return `${seconds}s left`;
    const minutes = Math.ceil(seconds / 60);
    if (minutes < 60) return `${minutes}m left`;
    return `${Math.floor(minutes / 60)}h ${minutes % 60}m left`;
}

function ProgressMeter({ transfer, label }: { transfer: Progress; label: string }) {
    const percent = transfer.size
        ? Math.floor(100 * transfer.bytes / transfer.size)
        : undefined;
    return (
        <div className="transfer-meter">
            <progress value={percent} max={100} aria-label={label} />
            <div className="transfer-meter-stats">
                <span>{fileSize(transfer.bytes)} of {fileSize(transfer.size)}</span>
                {transfer.bytes_per_second != null && <span>{fileSize(transfer.bytes_per_second)}/s</span>}
                {transfer.bytes < transfer.size && <span>{transfer.remaining_seconds == null
                    ? 'Estimating time…'
                    : remainingLabel(transfer.remaining_seconds)}</span>}
            </div>
        </div>
    );
}

export function ReceiveProgress({ receiving, notify }: {
    receiving: Progress | null;
    notify: Notify;
}) {
    const [canceled, setCanceled] = useState<string | null>(null);
    if (!receiving) return null;
    const transfer = receiving;

    async function cancel() {
        setCanceled(transfer.id);
        try {
            if (!(await invoke<boolean>('cancel_receive', { id: transfer.id }))) setCanceled(null);
        } catch (error) {
            setCanceled(null);
            notify({ text: String(error), error: true });
        }
    }

    return (
        <section className="transfer-panel receive-panel" aria-label="Receiving file">
            <h3>{transfer.filename}</h3>
            <p>From {transfer.peer}</p>
            {transfer.started && <ProgressMeter transfer={transfer} label="Receive progress" />}
            <div className="transfer-progress-actions">
                <p role="status">{canceled === transfer.id
                    ? 'Canceling…'
                    : !transfer.started
                      ? 'Waiting for the sender…'
                      : transfer.bytes === transfer.size ? 'Saving file…' : 'Receiving file…'}</p>
                <button type="button" className="transfer-button subtle" disabled={canceled === transfer.id}
                    onClick={() => void cancel()}>Cancel transfer</button>
            </div>
        </section>
    );
}
type DuplicateChoice = 'choose' | 'keep' | 'skip';
const duplicatePreferenceKey = 'airpeer-duplicate-choice';

function rememberedDuplicateChoice(): DuplicateChoice | undefined {
    try {
        const choice = localStorage.getItem(duplicatePreferenceKey);
        if (choice === 'keep' || choice === 'skip' || (choice === 'choose' && !isAndroid)) return choice;
    } catch { /* Use the platform default. */ }
}

export function IncomingOffer({
    offer,
    notify,
}: {
    offer: Offer;
    notify: Notify;
}) {
    const [action, setAction] = useState<'accept' | 'decline' | null>(null);
    const [handled, setHandled] = useState(false);
    const [failure, setFailure] = useState('');
    const [remember, setRemember] = useState(false);
    const [preferred] = useState(rememberedDuplicateChoice);
    const [duplicates, setDuplicates] = useState<DuplicateChoice>(preferred ?? (isAndroid ? 'keep' : 'choose'));
    const [rememberDuplicates, setRememberDuplicates] = useState(Boolean(preferred));

    const [receiveFolder, setReceiveFolder] = useState<string | null>(null);
    const [rememberFolder, setRememberFolder] = useState(false);

    useEffect(() => {
        if (isAndroid) return;
        let active = true;
        void invoke<string | null>('saved_receive_folder').then(
            folder => { if (active) setReceiveFolder(folder); },
            () => undefined,
        );
        return () => { active = false; };
    }, []);

    const [forgettingFolder, setForgettingFolder] = useState(false);
    const choosingLocation = action !== null || forgettingFolder;

    async function forgetFolder() {
        setForgettingFolder(true);
        try {
            await invoke('forget_receive_folder');
            setReceiveFolder(null);
            setFailure('');
        } catch (error) {
            setFailure(String(error));
        } finally {
            setForgettingFolder(false);
        }
    }

    async function decide(accept: boolean, useSavedFolder = false) {
        if (choosingLocation) return;
        setAction(accept ? 'accept' : 'decline');
        setFailure('');
        try {
            if (
                await invoke<boolean>('decide_transfer', {
                    offerId: offer.id,
                    accept,
                    remember: accept && remember,
                    skipIdentical: accept && duplicates === 'skip',
                    ...(!isAndroid && {
                        keepBoth: accept && duplicates === 'keep',
                        useSavedFolder: accept && useSavedFolder,
                        rememberFolder: accept && !useSavedFolder && rememberFolder,
                    }),
                })
            ) {
                if (accept) {
                    try {
                        if (rememberDuplicates) localStorage.setItem(duplicatePreferenceKey, duplicates);
                        else localStorage.removeItem(duplicatePreferenceKey);
                    } catch { /* The transfer is already approved. */ }
                }
                setHandled(true);
            }
        } catch (error) {
            const text = String(error);
            setFailure(text);
            notify({ text, error: true });
        } finally {
            setAction(null);
        }
    }

    if (handled) return null;
    const multiple = offer.files.length > 1;
    return (
        <Dialog titleId="incoming-title" onDismiss={() => decide(false)} dismissDisabled={choosingLocation} implicitDismiss={false}>
            <h2 id="incoming-title">{multiple ? 'Incoming files' : 'Incoming file'}</h2>
            <p>
                From <strong>{offer.sender}</strong> {offer.sender_verified ? '(paired device)' : '(unverified name)'}
            </p>
            <div className="offer-file">
                <span className="symbol" aria-hidden="true">
                    dns
                </span>
                <div>
                    <strong>{offer.filename}</strong>
                    <p>{fileSize(offer.size)}</p>
                </div>
            </div>
            {multiple && <ul className="batch-list" aria-label="Incoming files">
                {offer.files.map(file => <li key={file.filename}><span>{file.filename}</span><small>{fileSize(file.size)}</small></li>)}
            </ul>}
            {!isAndroid && (
                <fieldset className="duplicate-policy receive-folder" disabled={choosingLocation}>
                    <legend>Receive folder</legend>
                    {receiveFolder && <>
                        <p>Save to <strong className="receive-folder-path">{receiveFolder}</strong></p>
                        <p>Saving here keeps both files if their names conflict.</p>
                        <button type="button" className="transfer-button subtle" onClick={() => void forgetFolder()}>
                            Forget saved folder
                        </button>
                    </>}
                    <label className="pairing-choice">
                        <input type="checkbox" checked={rememberFolder}
                            onChange={event => setRememberFolder(event.currentTarget.checked)} />
                        <span>{receiveFolder ? 'Remember a different folder if chosen' : 'Remember the folder I choose'}</span>
                    </label>
                </fieldset>
            )}
            {isAndroid && <p>Find received files in History and save a copy using Android’s Files picker.</p>}
            <fieldset className="duplicate-policy" disabled={choosingLocation}>
                    <legend>If a filename already exists</legend>
                    {!isAndroid && <label className="pairing-choice">
                        <input type="radio" name="duplicates" checked={duplicates === 'choose'}
                            onChange={() => setDuplicates('choose')} />
                        <span>Choose a different location</span>
                    </label>}
                    <label className="pairing-choice">
                        <input type="radio" name="duplicates" checked={duplicates === 'keep'}
                            onChange={() => setDuplicates('keep')} />
                        <span>Keep both<small>{isAndroid ? 'Save a separate copy in History.' : 'Add a number to the incoming filename.'}</small></span>
                    </label>
                    <label className="pairing-choice">
                        <input type="radio" name="duplicates" checked={duplicates === 'skip'}
                            onChange={() => setDuplicates('skip')} />
                        <span>Skip identical files<small>{isAndroid ? 'Check previously received files in Airpeer. ' : ''}Keep both when contents differ or the sender uses an older Airpeer version.</small></span>
                    </label>
                    <label className="pairing-choice">
                        <input type="checkbox" checked={rememberDuplicates}
                            onChange={event => setRememberDuplicates(event.currentTarget.checked)} />
                        <span>Remember duplicate handling</span>
                    </label>
            </fieldset>
            {offer.can_remember && (
                <label className="pairing-choice">
                    <input type="checkbox" checked={remember} disabled={choosingLocation}
                        onChange={event => setRemember(event.currentTarget.checked)} />
                    <span>Remember this sender<small>Future sends can skip the code. You still approve every file.</small></span>
                </label>
            )}
            {failure && (
                <p className="transfer-error" role="alert">
                    {failure}
                </p>
            )}
            <div className="dialog-actions">
                <button
                    type="button"
                    className="transfer-button subtle"
                    autoFocus
                    disabled={choosingLocation}
                    data-dialog-dismiss
                >
                    {action === 'decline' ? 'Declining…' : 'Decline'}
                </button>
                {receiveFolder && (
                    <button type="button" className="transfer-button subtle"
                        disabled={choosingLocation} onClick={() => void decide(true)}>
                        Choose another location
                    </button>
                )}
                <button
                    type="button"
                    className="transfer-button"
                    disabled={choosingLocation}
                    onClick={() => void decide(true, Boolean(receiveFolder))}
                >
                    {action === 'accept'
                        ? 'Choosing location…'
                        : isAndroid ? 'Accept' : receiveFolder ? 'Accept and save here' : multiple || duplicates !== 'choose' ? 'Accept and choose folder' : 'Accept and save'}
                </button>
            </div>
        </Dialog>
    );
}

export type Preview = {
    id: string;
    filename: string;
    size: number;
    image: string | null;
    text: string | null;
    truncated: boolean;
};

export type ResendDraft = {
    id: string;
    name: string;
    transfer_batch: boolean;
    files: Preview[];
    missing: number;
};

type SendResult = 'sent' | 'canceled' | 'cancellation_unconfirmed' | { batch: { files: FileOutcome[] } };
type TrustStatus = { mode: 'code' | 'remembered' | 'changed'; name: string | null };

export function SendTransfer({
    peer, initialFiles, ownCode, progress, close, onSent, notify, sharedCount, onSharedUsed,
}: {
    peer: { id: string; name: string; transfer_batch?: boolean; nickname?: string };
    initialFiles?: Preview[];
    ownCode: string | null;
    progress: Progress | null;
    close: () => void;
    onSent: () => void;
    notify: Notify;
    sharedCount: number;
    onSharedUsed: () => void;
}) {
    const [code, setCode] = useState('');
    const [trust, setTrust] = useState<TrustStatus | null>(null);
    const [remember, setRemember] = useState(true);
    const [files, setFiles] = useState<Preview[]>(() => initialFiles ?? []);
    const [results, setResults] = useState<BatchFile[]>([]);
    const [showResults, setShowResults] = useState(false);
    const [selectedId, setSelectedId] = useState<string>();
    const [details, setDetails] = useState<Preview | null>(null);
    const selected = files.find(file => file.id === selectedId) ?? files[0];
    const preview = details?.id === selected?.id ? details : selected;
    const sendingLabel = files.length === 1 ? files[0].filename : `${files.length} files`;
    const staging = useRef(false);
    const handleDrop = useRef<(dropId: string) => void>(() => undefined);
    const [dragging, setDragging] = useState(false);
    const [choosing, setChoosing] = useState(false);
    const [attempt, setAttempt] = useState<string | null>(null);
    const [canceling, setCanceling] = useState(false);
    const [failure, setFailure] = useState('');
    const [imageError, setImageError] = useState(false);
    const field = useRef<HTMLInputElement>(null);
    const own = Boolean(ownCode && code === ownCode);
    const transfer = progress?.id === attempt ? progress : null;
    const allowsBatch = peer.transfer_batch === true;
    const ready = trust?.mode === 'remembered' || (trust?.mode === 'code' && /^\d{6}$/.test(code));
    const peerName = trust?.mode === 'remembered' && peer.nickname ? peer.nickname : trust?.name ?? peer.name;
    const dropActive = dragging && !choosing && trust?.mode !== 'changed';

    useEffect(() => {
        let active = true;
        invoke<TrustStatus>('trust_status', { peerId: peer.id }).then(
            status => { if (active) setTrust(status); },
            error => { if (active) setFailure(String(error)); },
        );
        return () => { active = false; };
    }, [peer.id]);

    function reportError(error: unknown) {
        const text = String(error);
        setFailure(text);
        notify({ text, error: true });
    }

    function updateCode(value: string) {
        setCode(value.replace(/\D/g, '').slice(0, 6));
        setFailure('');
    }

    async function pasteCode() {
        try {
            const value = await navigator.clipboard.readText();
            const digits = value.trim().replace(/[\s-]/g, '');
            if (!/^\d{6}$/.test(digits)) {
                setFailure('The clipboard does not contain a six-digit code.');
                return;
            }
            updateCode(digits);
        } catch {
            setFailure('Press Ctrl+V in the code field to paste.');
        }
        field.current?.focus();
    }

    useEffect(() => {
        const id = selected?.id;
        if (!id) return;
        let active = true;
        invoke<Preview>('file_preview', { draftId: id }).then(
            value => { if (active) { setDetails(value); setImageError(false); } },
            () => { if (active) setDetails(null); },
        );
        return () => { active = false; };
    }, [selected?.id]);

    useEffect(() => {
        handleDrop.current = dropId => {
            if (trust?.mode !== 'changed' && !attempt && !showResults) void choose(dropId);
        };
    });

    useEffect(() => {
        if (!isTauri() || isAndroid) return;
        const listener = listen<{ type: 'enter' | 'leave' } | { type: 'drop'; id: string }>(
            'airmesh-file-drag', ({ payload }) => {
                setDragging(payload.type === 'enter');
                if (payload.type === 'drop') handleDrop.current(payload.id);
            },
        );
        void listener.catch(console.error);
        return () => { void listener.then(unlisten => unlisten(), () => undefined); };
    }, []);

    async function choose(dropId?: string, shared = false) {
        if (staging.current) return;
        staging.current = true;
        setChoosing(true);
        setFailure('');
        try {
            const options = { peerId: peer.id, draftId: files[0]?.id ?? null };
            let queue: Preview[] | null;
            if (dropId) {
                queue = await invoke('stage_dropped_files', { ...options, dropId });
            } else if (shared && isWindows) {
                queue = await invoke('stage_explorer_files', options);
            } else {
                queue = await invoke('choose_file', shared ? { ...options, shared } : options);
            }
            if (queue?.length) {
                setFiles(queue);
                setSelectedId(queue[files.length]?.id ?? queue[0].id);
            }
        } catch (error) {
            reportError(error);
        } finally {
            if (shared) onSharedUsed();
            staging.current = false;
            setChoosing(false);
        }
    }

    function discard() {
        const draftId = files[0]?.id;
        if (draftId) void invoke('discard_draft', { draftId }).catch(() => {});
        setFiles([]);
        setSelectedId(undefined);
        setDetails(null);
    }

    async function removeSelected() {
        if (!selected || staging.current || attempt) return;
        staging.current = true;
        setChoosing(true);
        try {
            const queue = await invoke<Preview[]>('remove_draft_file', { draftId: selected.id });
            const index = files.findIndex(file => file.id === selected.id);
            setFiles(queue);
            setSelectedId(queue[Math.min(index, queue.length - 1)]?.id);
            setDetails(null);
            setFailure('');
        } catch (error) {
            reportError(error);
        } finally {
            staging.current = false;
            setChoosing(false);
        }
    }

    function dismiss() {
        discard();
        close();
    }

    async function send() {
        if (!files.length || staging.current || attempt || !ready) return;
        if (trust?.mode === 'code' && own) {
            reportError('Enter the receiving device’s code instead of your own.');
            return;
        }
        const attemptId = crypto.randomUUID();
        setFailure('');
        setAttempt(attemptId);
        try {
            const result = await invoke<SendResult>('send_file', {
                draftId: files[0].id, attemptId,
                code: trust?.mode === 'code' ? code : null,
                remember: trust?.mode === 'code' && remember,
            });
            if (result === 'sent') {
                onSent();
                if (results.length) {
                    setResults(batchResults(results, files.map(({ id, filename }) => ({ id, filename, outcome: 'sent' }))));
                    setFiles([]);
                    setShowResults(true);
                } else {
                    notify({ text: `Sent ${sendingLabel} to ${peerName}.` });
                    close();
                }
            } else if (typeof result === 'object') {
                const outcomes = result.batch.files;
                const current = files.map(({ id, filename }, index) => ({ id, filename, outcome: outcomes[index] }));
                const remaining = files.filter((_, index) => !delivered(outcomes[index]));
                setResults(batchResults(results, current));
                setFiles(remaining);
                setSelectedId(remaining[0]?.id);
                setShowResults(true);
                if (remaining.length < files.length) onSent();
            } else {
                notify(result === 'canceled'
                    ? { text: 'Transfer canceled.' }
                    : { text: 'Stopped sending. The receiver could not confirm cancellation.', error: true });
                if (!results.length) dismiss();
                else setShowResults(true);
            }
        } catch (error) {
            reportError(error);
        } finally {
            setAttempt(null);
            setCanceling(false);
        }
    }

    const unconfirmed = results.some(result =>
        result.outcome === 'unconfirmed' && files.some(file => file.id === result.id));

    async function cancel() {
        if (!attempt || canceling) return;
        setCanceling(true);
        try {
            if (!(await invoke<boolean>('cancel_send', { id: attempt }))) setCanceling(false);
        } catch (error) {
            reportError(error);
            setCanceling(false);
        }
    }

    return (
        <Dialog titleId="send-title" onDismiss={dismiss} dismissDisabled={Boolean(attempt || choosing)}>
            <h2 id="send-title">{attempt ? `Sending to ${peerName}` : showResults ? 'Transfer results' : `Send to ${peerName}`}</h2>
            {attempt ? (
                <>
                    <p className="sending-file"><strong>{sendingLabel}</strong></p>
                    {transfer?.started && <ProgressMeter transfer={transfer} label="Send progress" />}
                    <p role="status">{canceling
                        ? 'Canceling…'
                        : transfer?.reconnecting
                          ? 'Connection interrupted. Reconnecting to the same device…'
                          : !transfer
                          ? 'Contacting the receiver…'
                          : !transfer.started
                            ? 'Waiting for approval…'
                            : transfer.bytes === transfer.size ? 'Waiting for the receiver to save…' : 'Sending…'}</p>
                    {failure && <p className="transfer-error" role="alert">{failure}</p>}
                    <div className="dialog-actions">
                        <button type="button" className="transfer-button subtle" disabled={canceling}
                            onClick={() => void cancel()}>Cancel transfer</button>
                    </div>
                </>
            ) : showResults ? (
                <>
                    <BatchResults files={results} />
                    {unconfirmed && <p>Check with the receiver before retrying unconfirmed files. They may already be saved.</p>}
                    {files.length > 0 && <p>The receiver will need to approve the retry.</p>}
                    {failure && <p className="transfer-error" role="alert">{failure}</p>}
                    <div className="dialog-actions">
                        {files.length > 0 && <button type="button" className="transfer-button subtle"
                            onClick={() => { setShowResults(false); setFailure(''); }}>Review remaining files</button>}
                        <button type="button" className={files.length ? 'transfer-button subtle' : 'transfer-button'}
                            data-dialog-dismiss>{files.length ? 'Close' : 'Done'}</button>
                        {files.length > 0 && <button type="button" className="transfer-button" disabled={!ready || own}
                            onClick={() => void send()}>{unconfirmed ? 'Retry remaining files' : 'Retry failed files'}</button>}
                    </div>
                </>
            ) : (
                <form className="send-form" onSubmit={event => { event.preventDefault(); void send(); }}>
                    {!trust && !failure && <p role="status">Checking saved pairing…</p>}
                    {trust?.mode === 'remembered' &&
                        <p className="paired-status"><span className="symbol" aria-hidden="true">check</span> Paired device. Ready to send.</p>}
                    {trust?.mode === 'changed' &&
                        <p className="transfer-error" role="alert">This device’s identity changed. Verify it in person before using Paired devices to forget it and pair again.</p>}
                    {trust?.mode === 'code' && <>
                    <div className="code-label">
                        <label htmlFor="peer-code">Receiver’s six-digit code</label>
                        <button type="button" className="paste-code" onClick={() => void pasteCode()}>Paste code</button>
                    </div>
                    <div className="code-entry">
                        <div className="code-digits" aria-hidden="true">
                            {Array.from({ length: 6 }, (_, index) => (
                                <span key={index} className={`code-digit ${code[index] ? 'filled' : ''} ${index === code.length ? 'next-digit' : ''}`}>{code[index] ?? ''}</span>
                            ))}
                        </div>
                        <input ref={field} id="peer-code" value={code} onChange={event => updateCode(event.currentTarget.value)}
                            onPaste={event => { event.preventDefault(); updateCode(event.clipboardData.getData('text')); }}
                            inputMode="numeric" autoFocus={!isAndroid} autoComplete="one-time-code" spellCheck={false}
                            aria-invalid={own} aria-describedby={own ? 'own-code-error' : undefined} />
                    </div>
                    {own && <p id="own-code-error" className="transfer-error">That’s this device’s code.</p>}
                    <label className="pairing-choice">
                        <input type="checkbox" checked={remember} onChange={event => setRemember(event.currentTarget.checked)} />
                        <span>Remember this receiver if it approves pairing</span>
                    </label>
                    </>}
                    <div className={isAndroid ? 'mobile-picker' : `drop-zone${dropActive ? ' drag-active' : ''}`}>
                        <div>
                            {!isAndroid && <strong>{dropActive ? 'Release to add files' : files.length ? 'Drop more files here' : 'Drop files here'}</strong>}
                            <small>{choosing ? 'Adding files…' : allowsBatch ? 'Up to 24 files per batch' : 'This device supports one file at a time'}</small>
                        </div>
                        <button type="button" className="transfer-button subtle"
                            disabled={choosing || !trust || trust.mode === 'changed'} onClick={() => void choose()}>{isAndroid && files.length > 0 ? 'Add files' : allowsBatch ? 'Choose files' : 'Choose file'}</button>
                        {sharedCount > 0 && files.length === 0 && (
                            <button type="button" className="transfer-button" disabled={choosing || !trust || trust.mode === 'changed' || (!allowsBatch && sharedCount > 1)}
                                onClick={() => void choose(undefined, true)}>Use shared {sharedCount === 1 ? 'file' : 'files'}</button>
                        )}
                        {sharedCount > 1 && !allowsBatch && <p>This receiver supports one file at a time. Share a single file or update the receiver.</p>}
                    </div>
                    {files.length > 1 && <ul className="batch-list" aria-label="Files to send">
                        {files.map(file => <li key={file.id}>
                            <button type="button" aria-pressed={file.id === selected?.id}
                                onClick={() => setSelectedId(file.id)}>
                                <span>{file.filename}</span><small>{fileSize(file.size)}</small>
                            </button>
                        </li>)}
                    </ul>}
                    {preview && (
                        <div className="file-preview" aria-label="File preview">
                            <div className="preview-heading">
                                <strong>{preview.filename}</strong>
                                <span className="transfer-size">{fileSize(preview.size)}</span>
                            </div>
                            {preview.image && !imageError && <img src={preview.image} alt={`Preview of ${preview.filename}`} onError={() => setImageError(true)} />}
                            {preview.text !== null && <pre tabIndex={0}>{preview.text}{preview.truncated && '\n…'}</pre>}
                            <button type="button" className="transfer-button subtle" disabled={choosing}
                                aria-label={`Remove ${preview.filename} from the send queue`}
                                onClick={() => void removeSelected()}>Remove file</button>
                        </div>
                    )}
                    {failure && <p className="transfer-error" role="alert">{failure}</p>}
                    <div className="dialog-actions">
                        <button type="button" className="transfer-button subtle" disabled={choosing} data-dialog-dismiss>Cancel</button>
                        {files.length > 0 && <>
                            <button type="button" className="transfer-button subtle" disabled={choosing}
                                onClick={discard}>Clear files</button>
                            <button className="transfer-button" disabled={choosing || !ready || own} type="submit">
                                {results.length ? 'Retry selected files' : files.length > 1 ? `Send ${files.length} files` : 'Send file'}
                            </button>
                        </>}
                    </div>
                </form>
            )}
        </Dialog>
    );
}
type Entry = {
    id: string;
    filename: string;
    size: number;
    from: string;
    to: string;
    direction: 'sent' | 'received';
    timestamp: number;
    batch_id?: string;
    saved_directory?: string;
    saved_filename?: string;
    already_present?: boolean;
    can_resend?: boolean;
};
type History = { entries: Entry[]; error: string | null };

function historyGroups(entries: Entry[]) {
    const groups = new Map<string, Entry[]>();
    let previous: Entry | undefined;
    let previousKey = '';
    for (const entry of entries) {
        const sameLegacyMinute = previous && !entry.batch_id && !previous.batch_id &&
            entry.direction === previous.direction && entry.from === previous.from &&
            entry.to === previous.to && Math.floor(entry.timestamp / 60) === Math.floor(previous.timestamp / 60);
        const key = entry.batch_id ? `${entry.direction}:${entry.batch_id}` :
            sameLegacyMinute ? previousKey : entry.id;
        const group = groups.get(key);
        if (group) group.push(entry);
        else groups.set(key, [entry]);
        previous = entry;
        previousKey = key;
    }
    return groups;
}

function HistoryTime({ timestamp }: { timestamp: number }) {
    const date = new Date(timestamp * 1000);
    return <time dateTime={date.toISOString()}>{date.toLocaleString([], {
        dateStyle: 'medium', timeStyle: 'short',
    })}</time>;
}

function HistoryDirection({ direction }: { direction: Entry['direction'] }) {
    return <span className={`status history-direction ${direction}`}>
        {direction === 'sent' ? 'Sent' : 'Received'}
    </span>;
}

export function ReceivedFileActions({ historyId, notify, filename, labeled = false, hasFile = true }: {
    historyId: string;
    notify: Notify;
    filename?: string;
    labeled?: boolean;
    hasFile?: boolean;
}) {
    const [opening, setOpening] = useState(false);
    const label = isAndroid ? 'Save a copy' : 'Show in folder';
    const Icon = isAndroid ? Download : FolderOpen;
    async function open(command: 'open_saved_folder' | 'open_received_file') {
        setOpening(true);
        try {
            await invoke(command, { historyId });
        } catch (error) {
            notify({ text: String(error), error: true });
        } finally {
            setOpening(false);
        }
    }
    return (
        <div className={labeled ? 'received-actions folder-action-labeled' : 'received-actions'}>
            {hasFile && <button className="folder-action" type="button"
                title="Open file" aria-label={filename ? `Open ${filename}` : 'Open file'}
                disabled={opening} onClick={() => void open('open_received_file')}>
                {labeled ? 'Open file' : <ExternalLink size={20} aria-hidden="true" />}
            </button>}
            <button className="folder-action" type="button"
                title={label} aria-label={filename ? `${label} for ${filename}` : label}
                disabled={opening} onClick={() => void open('open_saved_folder')}>
                {labeled ? label : <Icon size={20} aria-hidden="true" />}
            </button>
        </div>
    );
}

const historyFilterPreference = 'airpeer-history-filters';

function SaveBatch({ id, notify }: { id: string; notify: Notify }) {
    const [saving, setSaving] = useState(false);
    async function save() {
        setSaving(true);
        try {
            const { saved, failed } = await invoke<{ saved: number; failed: number }>('export_received_batch', { batchId: id });
            if (failed) {
                notify({ text: `Saved ${saved} of ${saved + failed} files. ${failed} couldn’t be copied.`, error: true });
            } else if (saved) {
                notify({ text: `Saved ${saved} ${saved === 1 ? 'file' : 'files'}.` });
            }
        } catch (error) {
            notify({ text: String(error), error: true });
        } finally {
            setSaving(false);
        }
    }
    return <div className="batch-export">
        <button type="button" className="transfer-button subtle" disabled={saving} onClick={() => void save()}>
            <Download size={18} aria-hidden="true" />
            {saving ? 'Saving batch…' : 'Save batch'}
        </button>
    </div>;
}

function useHistoryFilters() {
    const [filters, setFilters] = useState(() => {
        try {
            const saved = JSON.parse(localStorage.getItem(historyFilterPreference) ?? 'null');
            return {
                search: typeof saved?.search === 'string' ? saved.search : '',
                direction: saved?.direction === 'sent' || saved?.direction === 'received'
                    ? saved.direction as string : 'all',
            };
        } catch {
            return { search: '', direction: 'all' };
        }
    });
    useEffect(() => {
        try {
            localStorage.setItem(historyFilterPreference, JSON.stringify(filters));
        } catch {
            // The current session still remembers the filters.
        }
    }, [filters]);
    return { filters, setFilters };
}

export const TransferHistory = memo(function TransferHistory({
    revision, notify, visible, onResend, resendDisabled,
}: {
    revision: string;
    notify: Notify;
    visible: boolean;
    onResend?: (id: string, batch?: boolean) => void;
    resendDisabled?: boolean;
}) {
    const [history, setHistory] = useState<History | null>(null);
    const [retry, setRetry] = useState(0);
    const failed = useRef(false);
    const { filters, setFilters } = useHistoryFilters();
    const { search, direction } = filters;
    useEffect(() => {
        if (visible && failed.current) setRetry(count => count + 1);
    }, [visible]);
    useEffect(() => {
        let active = true;
        function update(value: History) {
            if (!active) return;
            failed.current = Boolean(value.error);
            setHistory(value);
        }
        invoke<History>('transfer_history').then(
            update,
            () => update({ entries: [], error: 'Could not read transfer history.' }),
        );
        return () => {
            active = false;
        };
    }, [revision, retry]);
    const query = search.trim().toLowerCase();
    const matches = useMemo(() => Array.from(historyGroups(history?.entries ?? []), ([key, files]) => ({
        key,
        batchSource: files.length > 1 ? files.find(file => file.batch_id && file.can_resend) : undefined,
        files: files.filter(file => (direction === 'all' || file.direction === direction) &&
            [file.saved_filename ?? file.filename, file.filename, file.from, file.to]
                .some(value => value.toLowerCase().includes(query))),
    })).filter(group => group.files.length > 0), [history, direction, query]);

    return (
        <section className="nearby history" aria-labelledby="history-heading" hidden={!visible}>
            <div className="section-head">
                <h2 id="history-heading">Completed transfers</h2>
            </div>
            {history && history.entries.length > 0 && (
                <div className="vpn-fields history-filters" role="search" aria-label="Transfer history">
                    <label>Search history<input type="search" value={search}
                        placeholder="File or device name" onChange={event => setFilters({ ...filters, search: event.target.value })} /></label>
                    <label>Direction<select value={direction} onChange={event => setFilters({ ...filters, direction: event.target.value })}>
                        <option value="all">All transfers</option>
                        <option value="sent">Sent</option>
                        <option value="received">Received</option>
                    </select></label>
                </div>
            )}
            {history?.error && (
                <p className="transfer-error" role="alert">
                    {history.error}
                </p>
            )}
            {!history && (
                <p className="history-empty" role="status">
                    Loading history…
                </p>
            )}
            {history?.entries.length === 0 && !history.error && (
                <div className="empty">
                    <h3>No transfers yet</h3>
                    <p>Files you send or receive will appear here.</p>
                </div>
            )}
            {history && history.entries.length > 0 && matches.length === 0 && (
                <p className="history-empty" role="status">No transfers match these filters.</p>
            )}
            {matches.length > 0 && (
                <ul
                    className="peer-list history-list"
                    aria-label="Transfer history"
                >
                    {matches.map(({ key, files, batchSource }) => {
                        const [entry] = files;
                        const filename = entry.saved_filename ?? entry.filename;
                        const route = `From ${entry.from} to ${entry.to}`;
                        if (files.length === 1 && !batchSource) {
                            return (
                                <li className="peer history-entry" key={key}>
                                    <HistoryDirection direction={entry.direction} />
                                    <div className="peer-info">
                                        <strong>{filename}</strong>
                                        <p>{route}</p>
                                        {entry.already_present && <p>Identical file already present</p>}
                                    </div>
                                    <div className="history-meta">
                                        <HistoryTime timestamp={entry.timestamp} />
                                        <span>{fileSize(entry.size)}</span>
                                    </div>
                                    {onResend && entry.can_resend && (
                                        <button type="button" className="transfer-button subtle"
                                            disabled={resendDisabled} onClick={() => onResend(entry.id)}>
                                            Send again
                                        </button>
                                    )}
                                    {entry.saved_directory && <ReceivedFileActions historyId={entry.id} notify={notify}
                                        filename={filename} hasFile={isAndroid || Boolean(entry.saved_filename)} />}
                                </li>
                            );
                        }
                        const total = files.reduce((bytes, file) => bytes + file.size, 0);
                        return (
                            <li className="history-batch" key={key}>
                                <details open={query ? true : undefined}>
                                    <summary className="history-batch-summary">
                                        <HistoryDirection direction={entry.direction} />
                                        <span className="history-batch-title">
                                            <strong>{files.length} {files.length === 1 ? 'file' : 'files'}{!entry.batch_id && ' that minute'}</strong>
                                            <span>{route}</span>
                                        </span>
                                        <span className="history-meta">
                                            <HistoryTime timestamp={entry.timestamp} />
                                            <span>{fileSize(total)}</span>
                                        </span>
                                        <span className="symbol batch-chevron" aria-hidden="true">expand_more</span>
                                    </summary>
                                    {isAndroid && entry.direction === 'received' && entry.batch_id &&
                                        files.some(file => file.saved_directory) &&
                                        <SaveBatch id={entry.batch_id} notify={notify} />}
                                    {onResend && batchSource && (
                                        <div className="batch-export">
                                            <button type="button" className="transfer-button subtle"
                                                disabled={resendDisabled} onClick={() => onResend(batchSource.id, true)}>
                                                Send batch again
                                            </button>
                                        </div>
                                    )}
                                    <ul className="history-batch-files" aria-label={entry.batch_id ? 'Files in this transfer' : 'Files transferred that minute'}>
                                        {files.map(file => (
                                            <li key={file.id}>
                                                <strong>{file.saved_filename ?? file.filename}</strong>
                                                <small>{file.already_present ? 'Already present' : fileSize(file.size)}</small>
                                                {onResend && file.can_resend && (
                                                    <button type="button" className="transfer-button subtle"
                                                        aria-label={'Send ' + file.filename + ' again'}
                                                        disabled={resendDisabled} onClick={() => onResend(file.id)}>
                                                        Send again
                                                    </button>
                                                )}
                                                {file.saved_directory && <ReceivedFileActions historyId={file.id} notify={notify}
                                                    filename={file.saved_filename ?? file.filename} hasFile={isAndroid || Boolean(file.saved_filename)} />}
                                            </li>
                                        ))}
                                    </ul>
                                </details>
                            </li>
                        );
                    })}
                </ul>
            )}
        </section>
    );
});
