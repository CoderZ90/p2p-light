import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';
import { ConnectionQr } from './connection-qr-view';
import { ConnectionQrScan } from './connection-qr-scan';

type Link = { address: string; adapter: string; link: string };
type DirectDevice = { id: string; name: string; transfer_batch: boolean };

export function DirectConnect({
    connect,
}: {
    connect: (peer: DirectDevice) => void;
}) {
    const [open, setOpen] = useState(false);
    return (
        <>
            <button
                type="button"
                aria-haspopup="dialog"
                className="transfer-button device-id"
                onClick={() => setOpen(true)}
            >
                Direct connection
            </button>
            {open && (
                <ConnectionDialog
                    close={() => setOpen(false)}
                    connect={(peer) => {
                        setOpen(false);
                        connect(peer);
                    }}
                />
            )}
        </>
    );
}

function ConnectionDialog({
    close,
    connect,
}: {
    close: () => void;
    connect: (peer: DirectDevice) => void;
}) {
    const [input, setInput] = useState('');
    const [links, setLinks] = useState<Link[]>([]);
    const [selection, setSelection] = useState(0);
    const [status, setStatus] = useState('');
    const [busy, setBusy] = useState(false);
    const [showQr, setShowQr] = useState(false);
    const [scan, setScan] = useState(false);
    const selected = links[selection];

    async function showLinks() {
        try {
            const available = await invoke<Link[]>('connection_links');
            setLinks(available);
            setSelection(0);
            setStatus(
                available.length ? '' : 'Connect to a network and try again.',
            );
        } catch (error) {
            setStatus(String(error));
        }
    }
    async function send() {
        if (busy) return;
        setBusy(true);
        setStatus('');
        try {
            connect(
                await invoke<DirectDevice>('open_connection_link', {
                    link: input.trim(),
                }),
            );
        } catch (error) {
            setStatus(String(error));
            setBusy(false);
        }
    }
    return (
        <Dialog titleId="vpn-title" onDismiss={close} dismissDisabled={busy}>
            <h2 id="vpn-title">Direct connection</h2>
            <p>
                Scan the receiver’s QR code, paste its Airpeer link, or enter
                its IP address.
            </p>
            <details>
                <summary>Connect with a cable</summary>
                <p>
                    Connect both devices by Ethernet, or turn on USB tethering
                    on your Android phone after plugging it in. Internet access
                    is optional.
                </p>
                <p>
                    On the receiver, show the addresses below and choose the
                    Ethernet or USB adapter. Enter that IP on the sender if the
                    receiver does not appear under Nearby devices.
                </p>
                <p>
                    For a direct Ethernet cable, addresses starting with 169.254
                    can work. If neither device has an address, assign different
                    IPv4 addresses on the same subnet.
                </p>
            </details>
            {selected ? (
                <div className="vpn-fields">
                    <label>
                        Your adapter and IP address
                        <select
                            value={selection}
                            onChange={(e) => {
                                setSelection(Number(e.target.value));
                                setStatus('');
                            }}
                        >
                            {links.map((item, index) => (
                                <option
                                    key={JSON.stringify([
                                        item.address,
                                        item.adapter,
                                    ])}
                                    value={index}
                                >
                                    {item.adapter} · {item.address}
                                </option>
                            ))}
                        </select>
                    </label>
                    <label>
                        Your connection link
                        <input
                            value={selected.link}
                            readOnly
                            onFocus={(e) => e.target.select()}
                        />
                    </label>
                    <div className="qr-actions">
                        <button
                            type="button"
                            className="transfer-button subtle"
                            onClick={async () => {
                                try {
                                    await navigator.clipboard.writeText(
                                        selected.link,
                                    );
                                    setStatus('Link copied.');
                                } catch {
                                    setStatus(
                                        'Select the link above and copy it.',
                                    );
                                }
                            }}
                        >
                            Copy link
                        </button>
                        <button
                            type="button"
                            className="transfer-button subtle"
                            onClick={showLinks}
                        >
                            Refresh addresses
                        </button>
                        <button
                            type="button"
                            className="transfer-button subtle"
                            aria-expanded={showQr}
                            onClick={() => setShowQr(!showQr)}
                        >
                            {showQr ? 'Hide QR code' : 'Show QR code'}
                        </button>
                    </div>
                    {showQr && (
                        <ConnectionQr
                            key={selected.link}
                            link={selected.link}
                        />
                    )}
                </div>
            ) : (
                <button className="transfer-button subtle" onClick={showLinks}>
                    Show my addresses and link
                </button>
            )}
            <form
                onSubmit={(e) => {
                    e.preventDefault();
                    void send();
                }}
            >
                <div className="vpn-fields">
                    <label>
                        Receiver’s IP address or link
                        <input
                            value={input}
                            onChange={(e) => setInput(e.target.value)}
                            maxLength={200}
                            placeholder="192.168.1.42"
                            autoCapitalize="none"
                            spellCheck={false}
                        />
                    </label>
                </div>
                <button
                    type="button"
                    className="transfer-button subtle"
                    disabled={busy}
                    aria-expanded={scan}
                    onClick={() => setScan(!scan)}
                >
                    {scan ? 'Close QR scanner' : 'Scan QR code'}
                </button>
                {scan && (
                    <ConnectionQrScan
                        onScan={(link) => {
                            setInput(link);
                            setScan(false);
                            setStatus(
                                'QR code read. Choose Continue to send to check the receiver.',
                            );
                        }}
                    />
                )}
                <p role="status" hidden={!status && !busy}>
                    {busy ? 'Checking the receiver’s connection…' : status}
                </p>
                <div className="dialog-actions">
                    <button
                        type="button"
                        className="transfer-button subtle"
                        disabled={busy}
                        data-dialog-dismiss
                    >
                        Close
                    </button>
                    <button
                        className="transfer-button"
                        disabled={!input.trim() || busy}
                    >
                        {busy ? 'Connecting…' : 'Continue to send'}
                    </button>
                </div>
            </form>
        </Dialog>
    );
}
