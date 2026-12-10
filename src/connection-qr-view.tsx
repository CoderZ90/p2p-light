import { useEffect, useRef, useState } from 'react';
import { makeConnectionQr } from './connection-qr';

export function ConnectionQr({ link }: { link: string }) {
    const [image, setImage] = useState('');
    const [failed, setFailed] = useState(false);
    const figure = useRef<HTMLElement>(null);
    useEffect(() => {
        let active = true;
        void makeConnectionQr(link).then(
            value => { if (active) setImage(value); },
            () => { if (active) setFailed(true); },
        );
        return () => { active = false; };
    }, [link]);
    useEffect(() => {
        if (image) figure.current?.scrollIntoView({ block: 'nearest' });
    }, [image]);
    if (failed) return <p role="status">Couldn’t create the QR code. Copy the connection link instead.</p>;
    if (!image) return <p role="status">Creating QR code…</p>;
    return <figure ref={figure} className="connection-qr">
        <img src={image} alt="Airpeer direct connection QR code" />
        <figcaption>Scan with Airpeer on the sending device.</figcaption>
    </figure>;
}
