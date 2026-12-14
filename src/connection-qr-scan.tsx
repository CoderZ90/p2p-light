import { useEffect, useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { connectionQrReader, isAirpeerQr } from './connection-qr';

export function ConnectionQrScan({ onScan }: { onScan: (link: string) => void }) {
    const [camera, setCamera] = useState(false);
    const [capturing, setCapturing] = useState(false);
    const [status, setStatus] = useState('');
    const video = useRef<HTMLVideoElement>(null);
    const choose = useRef<HTMLInputElement>(null);
    const accept = useRef(onScan);
    accept.current = onScan;
    const imageRequest = useRef(0);
    const mounted = useRef(true);

    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
            imageRequest.current++;
        };
    }, []);

    function submit(value: string) {
        if (!isAirpeerQr(value)) {
            setStatus('That QR code isn’t an Airpeer connection link.');
            return false;
        }
        setCamera(false);
        accept.current(value);
        return true;
    }

    useEffect(() => {
        if (!camera || !video.current) return;
        const element = video.current;
        let active = true;
        let timer: number | undefined;
        let stream: MediaStream | undefined;
        async function start() {
            try {
                const read = await connectionQrReader();
                if (!active) return;
                stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: 'environment' } } });
                if (!active) {
                    stream.getTracks().forEach(track => track.stop());
                    return;
                }
                element.srcObject = stream;
                await element.play();
                if (!active) return;
                setStatus('Point the camera at the receiver’s QR code.');
                timer = window.setInterval(() => {
                    const value = read(element, element.videoWidth, element.videoHeight);
                    if (value && submit(value)) window.clearInterval(timer);
                }, 250);
            } catch {
                if (!active) return;
                setCamera(false);
                setStatus('Camera unavailable. Choose a QR image or paste the connection link.');
            }
        }
        void start();
        return () => {
            active = false;
            window.clearInterval(timer);
            stream?.getTracks().forEach(track => track.stop());
            element.srcObject = null;
        };
    }, [camera]);

    async function fromImage(file: Blob) {
        const request = ++imageRequest.current;
        setCamera(false);
        setStatus('Reading QR image…');
        try {
            if (file.size > 20 * 1024 * 1024) throw new Error();
            const read = await connectionQrReader();
            const image = await createImageBitmap(file);
            try {
                if (request !== imageRequest.current) return;
                const value = read(image, image.width, image.height);
                if (value) submit(value);
                else setStatus('No QR code found. Choose a clear image of the code.');
            } finally {
                image.close();
            }
        } catch {
            if (request === imageRequest.current) setStatus('Couldn’t read that image. Try a smaller QR image.');
        }
    }

    async function fromCamera() {
        setCapturing(true);
        const request = ++imageRequest.current;
        setStatus('');
        try {
            const jpeg = await invoke<string | null>('capture_qr_photo');
            if (!jpeg || request !== imageRequest.current) return;
            const bytes = Uint8Array.from(atob(jpeg), character => character.charCodeAt(0));
            await fromImage(new Blob([bytes], { type: 'image/jpeg' }));
        } catch {
            if (request === imageRequest.current) {
                setStatus('Camera unavailable. Choose a QR image or paste the connection link.');
            }
        } finally {
            if (mounted.current) setCapturing(false);
        }
    }

    function selected(event: React.ChangeEvent<HTMLInputElement>) {
        const file = event.currentTarget.files?.[0];
        event.currentTarget.value = '';
        if (file) void fromImage(file);
    }

    return <div className="qr-scan">
        <div className="qr-actions">
            <button type="button" className="transfer-button subtle" disabled={capturing} onClick={() => {
                imageRequest.current++;
                setStatus('');
                if (isTauri() && /Android/i.test(navigator.userAgent)) void fromCamera();
                else setCamera(!camera);
            }}>{camera ? 'Stop camera' : 'Scan with camera'}</button>
            <button type="button" className="transfer-button subtle" disabled={capturing} onClick={() => choose.current?.click()}>Choose QR image</button>
        </div>
        <input ref={choose} type="file" accept="image/*" hidden onChange={selected} />
        {camera && <video ref={video} muted playsInline aria-label="QR scanner camera preview" />}
        {status && <p role="status">{status}</p>}
    </div>;
}
