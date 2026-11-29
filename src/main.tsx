import { useEffect, useLayoutEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { IncomingTransfer, ReceiveCode, SendTransfer, type TransferSnapshot } from './transfers';
import './style.css';

type Device = { id: string; name: string; platform: string; transfer_port?: number };
type Snapshot = {
    local: Device | null;
    active: boolean;
    error: string | null;
    peers: (Device & { address: string })[];
};

function useAirMesh() {
    const [data, setData] = useState<Snapshot | null>(null);
    const [problem, setProblem] = useState('');
    const [transfers, setTransfers] = useState<TransferSnapshot | null>(null);
    useEffect(() => {
        if (!isTauri()) {
            setProblem(
                'Open the AirMesh desktop app to discover devices on your network.',
            );
            return;
        }
        let closed = false;
        let timer: ReturnType<typeof setTimeout>;
        async function refresh() {
            try {
                const [snapshot, transferSnapshot] = await Promise.all([
                    invoke<Snapshot>('discovery_snapshot'),
                    invoke<TransferSnapshot>('transfer_snapshot').catch(() => null),
                ]);
                if (!closed) {
                    setData(snapshot);
                    setTransfers(transferSnapshot);
                    setProblem('');
                }
            } catch (err) {
                if (!closed) {
                    setProblem(
                        `Cannot read discovery status. Retrying. ${String(err)}`,
                    );
                    setData(null);
                }
            } finally {
                if (!closed) timer = setTimeout(refresh, 2000);
            }
        }
        void refresh();
        return () => {
            closed = true;
            clearTimeout(timer);
        };
    }, []);
    return { data, transfers, problem: problem || data?.error || '' };
}

function Symbol({ name, className = "" }: { name: string; className?: string }) {
  return <span className={`symbol ${className}`} aria-hidden="true">{name}</span>
}

function App() {
  const { data, transfers, problem } = useAirMesh()
  const [selected, setSelected] = useState<Device | null>(null)
  const [sendResult, setSendResult] = useState<{ text: string; error: boolean } | null>(null)
  const [theme, setTheme] = useState<"dark" | "light">(() => {
    try { return localStorage.getItem("airmesh-theme") === "light" ? "light" : "dark" }
    catch { return "dark" }
  })

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = theme
    try { localStorage.setItem("airmesh-theme", theme) } catch { /* Session theme still applies. */ }
    if (isTauri()) void getCurrentWindow().setTheme(theme).catch(() => {
      // Native window theming is optional on the desktop platform.
    })
  }, [theme])

  const active = Boolean(data?.active && !problem)
  const peers = data?.peers ?? []
  const status = problem ? "Unavailable" : active ? "Listening" : "Starting"
  const local = data?.local
  return (
    <div className="shell">
      <header className="toolbar">
        <div className="brand"><span className="brand-mark"><Symbol name="podcasts" /></span>AirMesh</div>
        <div className="theme-control" role="group" aria-label="Appearance">
          <button type="button" aria-label="Dark theme" title="Dark theme" aria-pressed={theme === "dark"} onClick={() => setTheme("dark")}>
            <Symbol name="dark_mode" />
          </button>
          <button type="button" aria-label="Light theme" title="Light theme" aria-pressed={theme === "light"} onClick={() => setTheme("light")}>
            <Symbol name="light_mode" />
          </button>
        </div>
      </header>

      <main>
        <div className="heading">
          <h1>Device discovery</h1>
          <p>Find devices and share files on your local network.</p>
        </div>

        <div className="workspace">
          <section className="identity" aria-labelledby="local-title">
            <h2 id="local-title">This device</h2>
            <div className="device-emblem"><Symbol name="desktop_windows" /></div>
            <div className="local-info">
              <p className="device-name">{local?.name ?? (problem ? "Identity unavailable" : "Loading identity…")}</p>
              {local && <p className="platform">{local.platform}</p>}
            </div>
            <div className="identity-actions">
              {transfers?.code && <ReceiveCode code={transfers.code} />}
              {local && (
                <details className="device-id">
                  <summary><Symbol name="code" />Device ID<Symbol name="expand_more" className="chevron" /></summary>
                  <code>{local.id}</code>
                </details>
              )}
            </div>
            {transfers?.error && <p className="transfer-error" role="status">{transfers.error}</p>}
          </section>

          <section className="nearby" aria-labelledby="nearby-title">
            <div className="section-head">
              <h2 id="nearby-title">Nearby devices {active && <span className="count" aria-hidden="true">{peers.length}</span>}</h2>
              <span className={`status ${active ? "live" : problem ? "issue" : ""}`} role="status">
                <Symbol name={active ? "wifi" : problem ? "error" : "podcasts"} />{status}
              </span>
            </div>
            <span className="sr-only" role="status" aria-atomic="true">{active ? `${peers.length} nearby devices` : ""}</span>
            <IncomingTransfer snapshot={transfers} />
            {selected && <SendTransfer key={selected.id} peer={selected} close={() => setSelected(null)} setResult={setSendResult} />}
            {sendResult && <p className={`transfer-notice ${sendResult.error ? "transfer-error" : ""}`} role={sendResult.error ? "alert" : "status"}>{sendResult.text}</p>}

            {active && peers.length > 0 ? (
              <ul className="peer-list" aria-label="Discovered devices">
                {peers.map(peer => (
                  <li key={peer.id} className="peer">
                    <span className="peer-icon"><Symbol name="desktop_windows" /></span>
                    <div className="peer-info">
                      <strong>{peer.name}</strong>
                      <span className="platform">{peer.platform}</span>
                      <code className="address">{peer.address}</code>
                    </div>
                    {peer.transfer_port ? (
                      <button className="transfer-button subtle" type="button" disabled={selected !== null}
                        aria-label={`Send a file to ${peer.name}`}
                        onClick={() => { setSendResult(null); setSelected(peer) }}>Send</button>
                    ) : <span className="transfer-size">Discovery only</span>}
                  </li>
                ))}
              </ul>
            ) : (
              <div className={`empty ${problem ? "error-state" : ""}`} role="status">
                <div className="radar" key={status}><Symbol name={problem ? "error" : "radar"} /></div>
                <h3>{problem ? "Discovery unavailable" : active ? "Looking for nearby devices" : "Starting discovery"}</h3>
                <p>{problem || (active ? "Open AirMesh on another device on this network." : "Preparing the local discovery service…")}</p>
              </div>
            )}
          </section>
        </div>
      </main>
    </div>
  )
}

createRoot(document.getElementById("root")!).render(<App />)


