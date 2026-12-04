import { useCallback, useEffect, useRef, useState } from 'react';

const preference = 'airpeer-receive-sound';

export function useReceiveSound() {
    const [enabled, setEnabled] = useState(() => {
        try { return localStorage.getItem(preference) !== 'off'; }
        catch { return true; }
    });
    const audio = useRef<AudioContext | null>(null);
    const playing = useRef(false);

    useEffect(() => {
        if (!enabled || !window.AudioContext) return;
        function prepare() {
            if (audio.current || playing.current) return;
            const context = new AudioContext();
            audio.current = context;
            void context.resume().then(() => {
                if (!playing.current && context.state === 'running') return context.suspend();
            }).catch(() => {});
        }
        window.addEventListener('click', prepare, true);
        window.addEventListener('keydown', prepare, true);
        return () => {
            window.removeEventListener('click', prepare, true);
            window.removeEventListener('keydown', prepare, true);
            const context = audio.current;
            audio.current = null;
            playing.current = false;
            if (context) void context.close().catch(() => {});
        };
    }, [enabled]);

    const play = useCallback(async () => {
        const context = audio.current;
        if (!enabled || !context || playing.current) return;
        playing.current = true;
        try {
            await context.resume();
            const start = context.currentTime;
            const tone = context.createOscillator();
            const envelope = context.createGain();
            tone.frequency.value = 1174.66;
            envelope.gain.setValueAtTime(0.001, start);
            envelope.gain.exponentialRampToValueAtTime(0.14, start + 0.012);
            envelope.gain.exponentialRampToValueAtTime(0.001, start + 0.24);
            tone.connect(envelope).connect(context.destination);
            tone.onended = () => {
                tone.disconnect();
                envelope.disconnect();
                if (audio.current !== context) return;
                playing.current = false;
                if (context.state === 'running') void context.suspend().catch(() => {});
            };
            tone.start(start);
            tone.stop(start + 0.24);
        } catch {
            if (audio.current === context) playing.current = false;
        }
    }, [enabled]);

    function toggle() {
        const next = !enabled;
        setEnabled(next);
        try { localStorage.setItem(preference, next ? 'on' : 'off'); } catch {}
    }

    return { enabled, play, toggle };
}
