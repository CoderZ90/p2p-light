import { useLayoutEffect, useRef, type ReactNode } from 'react';

export function Dialog({
    titleId,
    onDismiss,
    children,
}: {
    titleId: string;
    onDismiss: () => void;
    children: ReactNode;
}) {
    const ref = useRef<HTMLDialogElement>(null);

    useLayoutEffect(() => {
        const dialog = ref.current;
        if (!dialog) return;
        dialog.showModal();
        return () => {
            dialog.close();
        };
    }, []);

    return (
        <dialog
            ref={ref}
            className="mesh-dialog"
            aria-labelledby={titleId}
            onCancel={(event) => {
                event.preventDefault();
                onDismiss();
            }}
        >
            {children}
        </dialog>
    );
}
