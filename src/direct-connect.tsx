import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Dialog } from './dialog';

type Link = { address: string; link: string };
type DirectDevice = { id: string; name: string; transfer_batch: boolean };

export function DirectConnect({ connect }: { connect: (peer: DirectDevice) => void }) {
    const [open, setOpen] = useState(false);
    return <>
        <button type="button" aria-haspopup="dialog" className="transfer-button device-id" onClick={() => setOpen(true)}>VPN connection</button>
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
            setStatus(available.length ? '' : 'Connect to your VPN and try again.');
        } catch (error) { setStatus(String(error)); }
    }
    async function send() {
        if (busy) return;
        setBusy(true);
        try { connect(await invoke<DirectDevice>('open_connection_link', { link: input.trim() })); }
        catch (error) { setStatus(String(error)); setBusy(false); }
    }
    return <Dialog titleId="vpn-title" onDismiss={() => { if (!busy) close(); }}>
        <h2 id="vpn-title">VPN connection</h2>
        <p>Both devices need a VPN route to each other. To receive files, share a link for your VPN address.</p>
        {link ? <div className="vpn-fields">
            <label>Your VPN address<select value={address} onChange={e => { setAddress(e.target.value); setStatus(''); }}>
                {links.map(item => <option key={item.address}>{item.address}</option>)}
            </select></label>
            <label>Your connection link<input value={link} readOnly onFocus={e => e.target.select()} /></label>
            <button className="transfer-button subtle" onClick={async () => {
                try { await navigator.clipboard.writeText(link); setStatus('Link copied.'); }
                catch { setStatus('Select the link above and copy it.'); }
            }}>Copy link</button>
        </div> : <button className="transfer-button subtle" onClick={showLinks}>Get my connection link</button>}
        <form onSubmit={e => { e.preventDefault(); void send(); }}>
            <div className="vpn-fields"><label>Receiver’s connection link<input value={input} onChange={e => setInput(e.target.value)}
                maxLength={200} placeholder="airpeer://…" autoCapitalize="none" spellCheck={false} /></label></div>
            {status && <p role="status">{status}</p>}
            <div className="dialog-actions">
                <button type="button" className="transfer-button subtle" disabled={busy} onClick={close}>Close</button>
                <button className="transfer-button" disabled={!input.trim() || busy}>Continue to send</button>
            </div>
        </form>
    </Dialog>;
}
