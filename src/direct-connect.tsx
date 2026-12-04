import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';

type Link = { address: string; link: string };
type DirectDevice = { id: string; name: string; transfer_batch: boolean };

export function DirectConnect({ connect }: { connect: (peer: DirectDevice) => void }) {
    const [open, setOpen] = useState(false);
    return <>
        <button type="button" aria-haspopup="dialog" className="transfer-button device-id" onClick={() => setOpen(true)}>Direct connection</button>
        {open && <ConnectionDialog close={() => setOpen(false)} connect={peer => { setOpen(false); connect(peer); }} />}
    </>;
}

function ConnectionDialog({ close, connect }: { close: () => void; connect: (peer: DirectDevice) => void }) {
    const [input, setInput] = useState('');
    const [links, setLinks] = useState<Link[]>([]);
    const [address, setAddress] = useState('');
    const [status, setStatus] = useState('');
    const [busy, setBusy] = useState(false);
    const link = links.find(item => item.address === address)?.link;

    async function showLinks() {
        try {
            const available = await invoke<Link[]>('connection_links');
            setLinks(available);
            setAddress(available[0]?.address ?? '');
            setStatus(available.length ? '' : 'Connect to a network and try again.');
        } catch (error) { setStatus(String(error)); }
    }
    async function send() {
        if (busy) return;
        setBusy(true);
        setStatus('');
        try { connect(await invoke<DirectDevice>('open_connection_link', { link: input.trim() })); }
        catch (error) { setStatus(String(error)); setBusy(false); }
    }
    return <Dialog titleId="vpn-title" onDismiss={() => { if (!busy) close(); }}>
        <h2 id="vpn-title">Direct connection</h2>
        <p>Enter the receiver’s IP address on your local network or VPN. You can also paste an Airpeer connection link.</p>
        {link ? <div className="vpn-fields">
            <label>Your IP address<select value={address} onChange={e => { setAddress(e.target.value); setStatus(''); }}>
                {links.map(item => <option key={item.address}>{item.address}</option>)}
            </select></label>
            <label>Your connection link<input value={link} readOnly onFocus={e => e.target.select()} /></label>
            <button className="transfer-button subtle" onClick={async () => {
                try { await navigator.clipboard.writeText(link); setStatus('Link copied.'); }
                catch { setStatus('Select the link above and copy it.'); }
            }}>Copy link</button>
        </div> : <button className="transfer-button subtle" onClick={showLinks}>Show my addresses and link</button>}
        <form onSubmit={e => { e.preventDefault(); void send(); }}>
            <div className="vpn-fields"><label>Receiver’s IP address or link<input value={input} onChange={e => setInput(e.target.value)}
                maxLength={200} placeholder="192.168.1.42" autoCapitalize="none" spellCheck={false} /></label></div>
            <p role="status" hidden={!status && !busy}>{busy ? 'Checking the receiver’s connection…' : status}</p>
            <div className="dialog-actions">
                <button type="button" className="transfer-button subtle" disabled={busy} onClick={close}>Close</button>
                <button className="transfer-button" disabled={!input.trim() || busy}>{busy ? 'Connecting…' : 'Continue to send'}</button>
            </div>
        </form>
    </Dialog>;
}
