import { useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"

type Offer = { id: string; sender: string; filename: string; size: number }
export type TransferSnapshot = {
  code: string | null
  error: string | null
  offer: Offer | null
  receiving: [Offer, number] | null
  notice: string | null
}

export function ReceiveCode({ code }: { code: string }) {
  const [copied, setCopied] = useState(false)
  const field = useRef<HTMLTextAreaElement>(null)
  return (
    <details className="receive-code" onToggle={() => setCopied(false)}>
      <summary>Receive code</summary>
      <p>Share this code with the sender. It changes when AirMesh restarts.</p>
      <textarea ref={field} rows={2} aria-label="Receive code" readOnly value={code}
        onFocus={event => event.currentTarget.select()} spellCheck={false} />
      <button type="button" className="transfer-button subtle" onClick={async () => {
        try {
          await navigator.clipboard.writeText(code)
          setCopied(true)
        } catch {
          field.current?.focus()
        }
      }}>{copied ? "Copied" : "Copy code"}</button>
    </details>
  )
}

function fileSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  const units = ["KiB", "MiB", "GiB", "TiB"]
  const level = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length)
  return `${(bytes / 1024 ** level).toLocaleString(undefined, { maximumFractionDigits: 1 })} ${units[level - 1]}`
}

export function IncomingTransfer({ snapshot }: { snapshot: TransferSnapshot | null }) {
  const [working, setWorking] = useState<string | null>(null)
  const [failure, setFailure] = useState<{ id: string; message: string } | null>(null)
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
  if (!offer) return snapshot?.notice ? <p className="transfer-notice" role="status">{snapshot.notice}</p> : null

  async function decide(id: string, accept: boolean) {
    setWorking(id)
    setFailure(null)
    try {
      await invoke("decide_transfer", { offerId: id, accept })
    } catch (error) {
      setFailure({ id, message: String(error) })
    } finally {
      setWorking(null)
    }
  }

  return (
    <section className="transfer-panel" aria-label="Incoming file request">
      <h3>Incoming file</h3>
      <p><strong>{offer.filename}</strong> <span className="transfer-size">{fileSize(offer.size)}</span></p>
      <p>From {offer.sender} (unverified)</p>
      <div className="transfer-actions">
        <button type="button" className="transfer-button" disabled={working !== null} onClick={() => void decide(offer.id, true)}>Choose save location</button>
        <button type="button" className="transfer-button subtle" disabled={working !== null} onClick={() => void decide(offer.id, false)}>Decline</button>
      </div>
      {failure?.id === offer.id && <p role="alert" className="transfer-error">{failure.message}</p>}
    </section>
  )
}

export function SendTransfer({
  peer, close, setResult,
}: {
  peer: { id: string; name: string }
  close: () => void
  setResult: (message: { text: string; error: boolean } | null) => void
}) {
  const [code, setCode] = useState("")
  const [sending, setSending] = useState(false)
  const valid = /^[\da-f]{32}$/i.test(code.replace(/[- ]/g, ""))

  async function send(event: React.FormEvent) {
    event.preventDefault()
    if (!valid || sending) return
    setResult(null)
    setSending(true)
    try {
      const sent = await invoke<boolean>("send_file", { peerId: peer.id, code })
      if (sent) {
        setResult({ text: `File sent to ${peer.name}.`, error: false })
        close()
      }
    } catch (error) {
      setResult({ text: String(error), error: true })
    } finally {
      setSending(false)
    }
  }

  return (
    <form className="transfer-panel" onSubmit={send} aria-label={`Send a file to ${peer.name}`}>
      <h3>Send to {peer.name}</h3>
      <label htmlFor="peer-code">Receive code from the other device</label>
      <input id="peer-code" value={code} onChange={event => setCode(event.currentTarget.value)}
        autoFocus autoComplete="off" spellCheck={false} disabled={sending} maxLength={47} />
      <div className="transfer-actions">
        <button className="transfer-button" disabled={!valid || sending} type="submit">Choose file</button>
        <button className="transfer-button subtle" disabled={sending} type="button" onClick={close}>Cancel</button>
      </div>
      {sending && <p role="status">Choose a file, then wait for the receiver to approve and save it.</p>}
    </form>
  )
}
