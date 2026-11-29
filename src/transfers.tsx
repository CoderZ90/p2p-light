import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';

type Offer = { id: string; sender: string; filename: string; size: number };
export type Notice = { text: string; error?: boolean };
type Notify = (notice: Notice) => void;
export type TransferSnapshot = {
    code: string | null;
    error: string | null;
    offer: Offer | null;
    receiving: [Offer, number] | null;
    notice: (Notice & { id: string }) | null;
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
        if (!code && !generating) void generate();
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
                            onClick={dismiss}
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

export function ReceiveProgress({
    receiving,
}: {
    receiving: TransferSnapshot['receiving'];
}) {
    if (!receiving) return null;
    const [offer, received] = receiving;
    const percent = offer.size ? Math.round((100 * received) / offer.size) : 0;
    return (
        <section className="transfer-panel" aria-label="Receiving file">
            <h3>Receiving {offer.filename}</h3>
            <progress value={percent} max={100} aria-label="Receive progress" />
            <p>
                {fileSize(received)} of {fileSize(offer.size)}
            </p>
        </section>
    );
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

    async function decide(accept: boolean) {
        if (action) return;
        setAction(accept ? 'accept' : 'decline');
        setFailure('');
        try {
            if (
                await invoke<boolean>('decide_transfer', {
                    offerId: offer.id,
                    accept,
                })
            )
                setHandled(true);
        } catch (error) {
            const text = String(error);
            setFailure(text);
            notify({ text, error: true });
        } finally {
            setAction(null);
        }
    }

    if (handled) return null;
    return (
        <Dialog titleId="incoming-title" onDismiss={() => void decide(false)}>
            <h2 id="incoming-title">Incoming file</h2>
            <p>
                From <strong>{offer.sender}</strong> (unverified name)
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
                    disabled={action !== null}
                    onClick={() => void decide(false)}
                >
                    {action === 'decline' ? 'Declining…' : 'Decline'}
                </button>
                <button
                    type="button"
                    className="transfer-button"
                    disabled={action !== null}
                    onClick={() => void decide(true)}
                >
                    {action === 'accept'
                        ? 'Choosing location…'
                        : 'Accept and save'}
                </button>
            </div>
        </Dialog>
    );
}

type Preview = {
    id: string;
    filename: string;
    size: number;
    image: string | null;
    text: string | null;
    truncated: boolean;
};

export function SendTransfer({
    peer,
    ownCode,
    close,
    onSent,
    notify,
}: {
    peer: { id: string; name: string };
    ownCode: string | null;
    close: () => void;
    onSent: () => void;
    notify: Notify;
}) {
    const [code, setCode] = useState('');
    const [preview, setPreview] = useState<Preview | null>(null);
    const [working, setWorking] = useState<'choosing' | 'sending' | null>(null);
    const [imageError, setImageError] = useState(false);
    const own = Boolean(ownCode && code === ownCode);

    async function choose() {
        setWorking('choosing');
        try {
            const file = await invoke<Preview | null>('choose_file', {
                peerId: peer.id,
            });
            if (file) {
                setPreview(file);
                setImageError(false);
            }
        } catch (error) {
            notify({ text: String(error), error: true });
        } finally {
            setWorking(null);
        }
    }

    async function send(event: React.FormEvent) {
        event.preventDefault();
        if (!preview || working || !/^\d{6}$/.test(code)) return;
        if (own) {
            notify({
                text: 'Enter the receiving device’s code instead of your own.',
                error: true,
            });
            return;
        }
        setWorking('sending');
        try {
            await invoke('send_file', { draftId: preview.id, code });
            notify({ text: `Sent ${preview.filename} to ${peer.name}.` });
            onSent();
            close();
        } catch (error) {
            notify({ text: String(error), error: true });
        } finally {
            setWorking(null);
        }
    }

    return (
        <form
            className="transfer-panel"
            onSubmit={send}
            aria-label={`Send a file to ${peer.name}`}
        >
            <h3>Send to {peer.name}</h3>
            <label htmlFor="peer-code">Receiving device’s six-digit code</label>
            <input
                id="peer-code"
                value={code}
                onChange={(event) =>
                    setCode(
                        event.currentTarget.value
                            .replace(/\D/g, '')
                            .slice(0, 6),
                    )
                }
                inputMode="numeric"
                autoFocus
                autoComplete="off"
                spellCheck={false}
                disabled={working !== null}
                aria-invalid={own}
                aria-describedby={own ? 'own-code-error' : undefined}
            />
            {own && (
                <p id="own-code-error" className="transfer-error">
                    That’s this device’s code.
                </p>
            )}
            {preview && (
                <div className="file-preview" aria-label="File preview">
                    <div className="preview-heading">
                        <strong>{preview.filename}</strong>
                        <span className="transfer-size">
                            {fileSize(preview.size)}
                        </span>
                    </div>
                    {preview.image && !imageError && (
                        <img
                            src={preview.image}
                            alt={`Preview of ${preview.filename}`}
                            onError={() => setImageError(true)}
                        />
                    )}
                    {preview.text !== null && (
                        <pre tabIndex={0}>
                            {preview.text}
                            {preview.truncated && '\n…'}
                        </pre>
                    )}
                    {(!preview.image || imageError) &&
                        preview.text === null && (
                            <p>Preview shows file details.</p>
                        )}
                </div>
            )}
            <div className="transfer-actions">
                {preview && (
                    <button
                        className="transfer-button"
                        disabled={working !== null || !/^\d{6}$/.test(code)}
                        type="submit"
                    >
                        Send file
                    </button>
                )}
                <button
                    className={`transfer-button ${preview ? 'subtle' : ''}`}
                    disabled={working !== null}
                    type="button"
                    onClick={() => void choose()}
                >
                    {preview ? 'Change file' : 'Choose file'}
                </button>
                <button
                    className="transfer-button subtle"
                    disabled={working !== null}
                    type="button"
                    onClick={close}
                >
                    Cancel
                </button>
            </div>
            {working === 'sending' && (
                <p role="status">
                    Waiting for approval. The file will send once accepted.
                </p>
            )}
        </form>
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
};
type History = { entries: Entry[]; error: string | null };

export function TransferHistory({ revision }: { revision: string }) {
    const [history, setHistory] = useState<History | null>(null);
    useEffect(() => {
        let active = true;
        invoke<History>('transfer_history').then(
            (value) => {
                if (active) setHistory(value);
            },
            () => {
                if (active)
                    setHistory({
                        entries: [],
                        error: 'Could not read transfer history.',
                    });
            },
        );
        return () => {
            active = false;
        };
    }, [revision]);

    return (
        <section className="nearby history" aria-labelledby="history-heading">
            <div className="section-head">
                <h2 id="history-heading">Completed transfers</h2>
            </div>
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
            {history && history.entries.length > 0 && (
                <ul
                    className="peer-list history-list"
                    aria-label="Transfer history"
                >
                    {history.entries.map((entry) => (
                        <li className="peer history-entry" key={entry.id}>
                            <span
                                className={`status history-direction ${entry.direction}`}
                            >
                                {entry.direction === 'sent'
                                    ? 'Sent'
                                    : 'Received'}
                            </span>
                            <div className="peer-info">
                                <strong>{entry.filename}</strong>
                                <p>
                                    From {entry.from} to {entry.to}
                                </p>
                            </div>
                            <div className="history-meta">
                                <time
                                    dateTime={new Date(
                                        entry.timestamp * 1000,
                                    ).toISOString()}
                                >
                                    {new Date(
                                        entry.timestamp * 1000,
                                    ).toLocaleString([], {
                                        dateStyle: 'medium',
                                        timeStyle: 'short',
                                    })}
                                </time>
                                <span>{fileSize(entry.size)}</span>
                            </div>
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );
}
