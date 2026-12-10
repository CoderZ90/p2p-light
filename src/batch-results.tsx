export type FileOutcome = 'sent' | 'skipped' | 'failed' | 'unconfirmed';

export type BatchFile = {
    id: string;
    filename: string;
    outcome: FileOutcome;
};

export function delivered(outcome: FileOutcome) {
    return outcome === 'sent' || outcome === 'skipped';
}

export function batchResults(previous: BatchFile[], current: BatchFile[]) {
    const updated = new Map(current.map(file => [file.id, file]));
    const known = new Set(previous.map(file => file.id));
    return [
        ...previous.map(file => updated.get(file.id) ?? file),
        ...current.filter(file => !known.has(file.id)),
    ];
}

const labels: Record<FileOutcome, string> = {
    sent: 'Sent',
    skipped: 'Already present',
    failed: 'Failed',
    unconfirmed: 'Unconfirmed',
};

export function BatchResults({ files }: { files: BatchFile[] }) {
    const confirmed = files.filter(file => delivered(file.outcome)).length;
    return <>
        <p role="status">{confirmed} of {files.length} files confirmed by the receiver.</p>
        <ul className="batch-results" aria-label="File results">
            {files.map(file => <li key={file.id}>
                <span>{file.filename}</span>
                <span className={`batch-outcome ${file.outcome}`}>{labels[file.outcome]}</span>
            </li>)}
        </ul>
    </>;
}
