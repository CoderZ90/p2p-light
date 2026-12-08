import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Bell, BellOff } from 'lucide-react';
import type { Notice } from './transfers';

export function BackgroundReceiving({ notify }: { notify: (notice: Notice) => void }) {
    const [enabled, setEnabled] = useState<boolean | null>(null);
    const [working, setWorking] = useState(false);
    const revision = useRef(0);
    const changing = useRef(false);

    useEffect(() => {
        function refresh() {
            if (document.hidden || changing.current) return;
            const request = ++revision.current;
            void invoke<boolean>('background_receiving_status').then(
                value => { if (request === revision.current) setEnabled(value === true); },
                () => { if (request === revision.current) setEnabled(false); },
            );
        }
        refresh();
        window.addEventListener('focus', refresh);
        document.addEventListener('visibilitychange', refresh);
        return () => {
            revision.current++;
            window.removeEventListener('focus', refresh);
            document.removeEventListener('visibilitychange', refresh);
        };
    }, []);

    async function toggle() {
        if (enabled === null || changing.current) return;
        changing.current = true;
        revision.current++;
        setWorking(true);
        try {
            const active = await invoke<boolean>('set_background_receiving', { enabled: !enabled });
            setEnabled(active);
            notify({ text: active
                ? 'Airpeer will notify you about incoming transfers in the background. You still approve them in the app.'
                : 'Background receiving is off.' });
        } catch (error) {
            notify({ text: String(error), error: true });
        } finally {
            changing.current = false;
            setWorking(false);
        }
    }

    const Icon = enabled ? Bell : BellOff;
    return (
        <button type="button" className={`transfer-button inline-flex items-center gap-2${enabled ? '' : ' subtle'}`}
            aria-pressed={enabled === true} disabled={enabled === null || working}
            aria-busy={working}
            onClick={() => void toggle()}>
            <Icon size={17} aria-hidden="true" />
            Background receiving
        </button>
    );
}
