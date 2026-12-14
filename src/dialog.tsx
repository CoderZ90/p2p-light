import { useLayoutEffect, useRef, type ReactNode } from 'react';

export function Dialog({
    titleId,
    onDismiss,
    dismissDisabled = false,
    implicitDismiss = true,
    children,
}: {
    titleId: string;
    onDismiss: () => void | Promise<void>;
    dismissDisabled?: boolean;
    implicitDismiss?: boolean;
    children: ReactNode;
}) {
    const ref = useRef<HTMLDialogElement>(null);
    const outsidePress = useRef(false);
    const closing = useRef(false);

    function outside(dialog: HTMLDialogElement, x: number, y: number) {
        const { left, right, top, bottom } = dialog.getBoundingClientRect();
        return x < left || x > right || y < top || y > bottom;
    }

    async function dismiss() {
        const dialog = ref.current;
        if (!dialog || dismissDisabled || closing.current) return;
        closing.current = true;
        let exit: Animation | undefined;
        try {
            if (
                dialog.animate &&
                !matchMedia('(prefers-reduced-motion: reduce)').matches
            ) {
                dialog.dataset.exiting = '';
                exit = dialog.animate(
                    [
                        { opacity: 1, transform: 'none' },
                        {
                            opacity: 0,
                            transform: 'translateY(8px) scale(.96)',
                            borderRadius: '42px',
                        },
                    ],
                    {
                        duration: 150,
                        easing: 'cubic-bezier(.4, 0, 1, 1)',
                        fill: 'forwards',
                    },
                );
                await exit.finished.catch(() => {});
            }
            if (ref.current === dialog) await onDismiss();
        } finally {
            closing.current = false;
            delete dialog.dataset.exiting;
            exit?.cancel();
        }
    }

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
            onPointerDown={(event) => {
                outsidePress.current =
                    event.target === event.currentTarget &&
                    outside(event.currentTarget, event.clientX, event.clientY);
            }}
            onClickCapture={(event) => {
                const clickedOutside =
                    outsidePress.current &&
                    event.target === event.currentTarget &&
                    outside(event.currentTarget, event.clientX, event.clientY);
                outsidePress.current = false;
                const dismissButton =
                    event.target instanceof Element &&
                    event.target.closest('[data-dialog-dismiss]');
                if (clickedOutside || dismissButton || closing.current) {
                    event.preventDefault();
                    event.stopPropagation();
                    if ((clickedOutside && implicitDismiss) || dismissButton)
                        void dismiss();
                }
            }}
            onSubmitCapture={(event) => {
                if (closing.current) {
                    event.preventDefault();
                    event.stopPropagation();
                }
            }}
            onCancel={(event) => {
                event.preventDefault();
                if (implicitDismiss) void dismiss();
            }}
        >
            {children}
        </dialog>
    );
}
