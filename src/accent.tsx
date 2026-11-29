import { useLayoutEffect, useState } from 'react';
import { Dialog } from './dialog';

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

export function AccentPicker() {
    const [accent, setAccent] = useState<Accent>(savedAccent);
    const [open, setOpen] = useState(false);

    useLayoutEffect(() => {
        document.documentElement.dataset.accent = accent;
        try {
            localStorage.setItem('airmesh-accent', accent);
        } catch {
            /* The current theme still applies. */
        }
    }, [accent]);

    return (
        <>
            <button
                type="button"
                className="accent-trigger"
                aria-haspopup="dialog"
                onClick={() => setOpen(true)}
            >
                <span
                    className="accent-swatch"
                    data-swatch={accent}
                    aria-hidden="true"
                />
                Accent
            </button>
            {open && (
                <Dialog titleId="accent-title" onDismiss={() => setOpen(false)}>
                    <h2 id="accent-title">Accent color</h2>
                    <div
                        className="accent-options"
                        role="group"
                        aria-label="Accent colors"
                    >
                        {accents.map((option) => (
                            <button
                                type="button"
                                key={option.id}
                                aria-pressed={accent === option.id}
                                autoFocus={accent === option.id}
                                onClick={() => setAccent(option.id)}
                            >
                                <span
                                    className="accent-swatch"
                                    data-swatch={option.id}
                                    aria-hidden="true"
                                />
                                {option.name}
                            </button>
                        ))}
                    </div>
                    <div className="dialog-actions">
                        <button
                            type="button"
                            className="transfer-button"
                            onClick={() => setOpen(false)}
                        >
                            Done
                        </button>
                    </div>
                </Dialog>
            )}
        </>
    );
}
