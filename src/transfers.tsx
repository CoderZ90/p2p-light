import { useEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"

type Offer = { id: string; sender: string; filename: string; size: number }
export type Notice = { text: string; error?: boolean }
type Notify = (notice: Notice) => void
export type TransferSnapshot = {
  code: string | null
  error: string | null
  offer: Offer | null
  receiving: [Offer, number] | null
  notice: (Notice & { id: string }) | null
}

export function DeviceCode({ code, notify, setCode }: {
  code: string | null; notify: Notify; setCode: (code: string) => void
}) {
  const field = useRef<HTMLInputElement>(null)
  const [generating, setGenerating] = useState(false)

  async function generate() {
    setGenerating(true)
    try { setCode(await invoke<string>("share_device_code")) }
    catch (error) { notify({ text: String(error), error: true }) }
    finally { setGenerating(false) }
  }

  async function copy() {
    if (!code) return
    try {
      await navigator.clipboard.writeText(code)
      notify({ text: "Device code copied." })
    } catch {
      field.current?.focus()
      notify({ text: "Could not copy automatically. The code is selected.", error: true })
    }
  }

  return (
    <details className="device-id" onToggle={event => {
      if (event.currentTarget.open && !code && !generating) void generate()
    }}>
      <summary>Device ID</summary>
      {code ? <>
        <input className="device-code" ref={field} aria-label="Device code" readOnly value={code}
          onFocus={event => event.currentTarget.select()} />
        <p>Share this code with the sender. It expires after 10 minutes.</p>
        <button type="button" className="transfer-button subtle" onClick={() => void copy()}>Copy code</button>
      </> : (
        <button type="button" className="transfer-button subtle" disabled={generating} onClick={() => void generate()}>
          {generating ? "Generating…" : "Generate code"}
        </button>
      )}
    </details>
  )
}

function fileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  const units = ["KiB", "MiB", "GiB", "TiB"]
  const level = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length)
  return `${(bytes / 1024 ** level).toLocaleString(undefined, { maximumFractionDigits: 1 })} ${units[level - 1]}`
}

export function IncomingTransfer({ snapshot, notify }: { snapshot: TransferSnapshot | null; notify: Notify }) {
  const [working, setWorking] = useState(false)
  if (snapshot?.receiving) {
    const [offer, received] = snapshot.receiving
    const percent = offer.size ? Math.round(100 * received / offer.size) : 0
    return (
      <section className="transfer-panel" aria-label="Receiving file">
        <h3>Receiving {offer.filename}</h3>
        <progress value={percent} max={100} aria-label="Receive progress" />
        <p>{fileSize(received)} of {fileSize(offer.size)}</p>
      </section>
    )
  }
  const offer = snapshot?.offer
  if (!offer) return null

  async function decide(id: string, accept: boolean) {
    setWorking(true)
    try { await invoke("decide_transfer", { offerId: id, accept }) }
    catch (error) { notify({ text: String(error), error: true }) }
    finally { setWorking(false) }
  }

  return (
    <section className="transfer-panel" aria-label="Incoming file request">
      <h3>Incoming file</h3>
      <p><strong>{offer.filename}</strong> <span className="transfer-size">{fileSize(offer.size)}</span></p>
      <p>From {offer.sender} (unverified name)</p>
      <div className="transfer-actions">
        <button type="button" className="transfer-button" disabled={working} onClick={() => void decide(offer.id, true)}>Choose save location</button>
        <button type="button" className="transfer-button subtle" disabled={working} onClick={() => void decide(offer.id, false)}>Decline</button>
      </div>
    </section>
  )
}

type Preview = { id: string; filename: string; size: number; image: string | null; text: string | null; truncated: boolean }

export function SendTransfer({ peer, ownCode, close, onSent, notify }: {
  peer: { id: string; name: string }
  ownCode: string | null
  close: () => void
  onSent: () => void
  notify: Notify
}) {
  const [code, setCode] = useState("")
  const [preview, setPreview] = useState<Preview | null>(null)
  const [working, setWorking] = useState<"choosing" | "sending" | null>(null)
  const [imageError, setImageError] = useState(false)
  const own = Boolean(ownCode && code === ownCode)

  async function choose() {
    setWorking("choosing")
    try {
      const file = await invoke<Preview | null>("choose_file", { peerId: peer.id })
      if (file) {
        setPreview(file)
        setImageError(false)
      }
    } catch (error) {
      notify({ text: String(error), error: true })
    } finally {
      setWorking(null)
    }
  }

  async function send(event: React.FormEvent) {
    event.preventDefault()
    if (!preview || working || !/^\d{6}$/.test(code)) return
    if (own) {
      notify({ text: "Enter the receiving device’s code instead of your own.", error: true })
      return
    }
    setWorking("sending")
    try {
      await invoke("send_file", { draftId: preview.id, code })
      notify({ text: `Sent ${preview.filename} to ${peer.name}.` })
      onSent()
      close()
    } catch (error) {
      notify({ text: String(error), error: true })
    } finally {
      setWorking(null)
    }
  }

  return (
    <form className="transfer-panel" onSubmit={send} aria-label={`Send a file to ${peer.name}`}>
      <h3>Send to {peer.name}</h3>
      <label htmlFor="peer-code">Receiving device’s six-digit code</label>
      <input id="peer-code" value={code} onChange={event => setCode(event.currentTarget.value.replace(/\D/g, "").slice(0, 6))}
        inputMode="numeric" autoFocus autoComplete="off" spellCheck={false} disabled={working !== null}
        aria-invalid={own} aria-describedby={own ? "own-code-error" : undefined} />
      {own && <p id="own-code-error" className="transfer-error">That’s this device’s code.</p>}
      {preview && (
        <div className="file-preview" aria-label="File preview">
          <div className="preview-heading">
            <strong>{preview.filename}</strong>
            <span className="transfer-size">{fileSize(preview.size)}</span>
          </div>
          {preview.image && !imageError && <img src={preview.image} alt={`Preview of ${preview.filename}`} onError={() => setImageError(true)} />}
          {preview.text !== null && <pre tabIndex={0}>{preview.text}{preview.truncated && "\n…"}</pre>}
          {(!preview.image || imageError) && preview.text === null && <p>Preview shows file details.</p>}
        </div>
      )}
      <div className="transfer-actions">
        {preview && <button className="transfer-button" disabled={working !== null || !/^\d{6}$/.test(code)} type="submit">Send file</button>}
        <button className={`transfer-button ${preview ? "subtle" : ""}`} disabled={working !== null} type="button" onClick={() => void choose()}>
          {preview ? "Change file" : "Choose file"}
        </button>
        <button className="transfer-button subtle" disabled={working !== null} type="button" onClick={close}>Cancel</button>
      </div>
      {working === "sending" && <p role="status">Waiting for approval. The file will send once accepted.</p>}
    </form>
  )
}

type Entry = { id: string; filename: string; size: number; from: string; to: string; direction: "sent" | "received"; timestamp: number }
type History = { entries: Entry[]; error: string | null }

export function TransferHistory({ revision }: { revision: string }) {
  const [history, setHistory] = useState<History | null>(null)
  useEffect(() => {
    let active = true
    invoke<History>("transfer_history").then(
      value => { if (active) setHistory(value) },
      () => { if (active) setHistory({ entries: [], error: "Could not read transfer history." }) },
    )
    return () => { active = false }
  }, [revision])

  return (
    <section className="nearby history" aria-labelledby="history-heading">
      <div className="section-head"><h2 id="history-heading">Completed transfers</h2></div>
      {history?.error && <p className="transfer-error" role="alert">{history.error}</p>}
      {!history && <p className="history-empty" role="status">Loading history…</p>}
      {history?.entries.length === 0 && !history.error &&
        <div className="empty"><h3>No transfers yet</h3><p>Files you send or receive will appear here.</p></div>}
      {history && history.entries.length > 0 && (
        <ul className="peer-list history-list" aria-label="Transfer history">
          {history.entries.map(entry => (
            <li className="peer history-entry" key={entry.id}>
              <span className={`status history-direction ${entry.direction}`}>{entry.direction === "sent" ? "Sent" : "Received"}</span>
              <div className="peer-info">
                <strong>{entry.filename}</strong>
                <p>From {entry.from} to {entry.to}</p>
              </div>
              <div className="history-meta">
                <time dateTime={new Date(entry.timestamp * 1000).toISOString()}>
                  {new Date(entry.timestamp * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}
                </time>
                <span>{fileSize(entry.size)}</span>
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
