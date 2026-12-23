import { useLayoutEffect, useState } from 'react';

const accents = [
    { id: 'lilac', name: 'Lilac' },
    { id: 'ocean', name: 'Ocean' },
    { id: 'sage', name: 'Sage' },
    { id: 'peach', name: 'Peach' },
] as const;
type Accent = (typeof accents)[number]['id'];

function savedAccent(): Accent {
    try {
        const saved = localStorage.getItem('airmesh-accent');
        return accents.find((accent) => accent.id === saved)?.id ?? 'lilac';
    } catch {
        return 'lilac';
    }
}

export function AccentPicker({ visible }: { visible: boolean }) {
    const [accent, setAccent] = useState<Accent>(savedAccent);

    useLayoutEffect(() => {
        document.documentElement.dataset.accent = accent;
        try {
            localStorage.setItem('airmesh-accent', accent);
        } catch {
            /* The current theme still applies. */
        }
    }, [accent]);

    if (!visible) return null;
    return (
        <div className="settings-row">
            <span id="accent-label">Accent color</span>
            <div className="accent-options" role="group" aria-labelledby="accent-label">
                {accents.map(option => (
                    <button type="button" key={option.id} aria-pressed={accent === option.id}
                        onClick={() => setAccent(option.id)}>
                        <span className="accent-swatch" data-swatch={option.id} aria-hidden="true" />
                        {option.name}
                    </button>
                ))}
            </div>
        </div>
    );
}
