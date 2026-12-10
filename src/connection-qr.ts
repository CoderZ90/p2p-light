export async function makeConnectionQr(link: string) {
    const { default: qrcode } = await import('qrcode-generator');
    const qr = qrcode(0, 'M');
    qr.addData(link, 'Byte');
    qr.make();
    return qr.createDataURL(5, 20);
}

export async function connectionQrReader() {
    const { default: decode } = await import('jsqr');
    const canvas = document.createElement('canvas');
    const context = canvas.getContext('2d', { willReadFrequently: true });
    if (!context) throw new Error('QR scanning is unavailable.');

    return (source: CanvasImageSource, width: number, height: number) => {
        if (!width || !height) return;
        const scale = Math.min(1, 1200 / Math.max(width, height));
        const scaledWidth = Math.max(1, Math.round(width * scale));
        const scaledHeight = Math.max(1, Math.round(height * scale));
        if (canvas.width !== scaledWidth || canvas.height !== scaledHeight) {
            canvas.width = scaledWidth;
            canvas.height = scaledHeight;
        }
        context.drawImage(source, 0, 0, canvas.width, canvas.height);
        const pixels = context.getImageData(0, 0, canvas.width, canvas.height);
        return decode(pixels.data, pixels.width, pixels.height, { inversionAttempts: 'dontInvert' })?.data.trim();
    };
}

export function isAirpeerQr(value: string) {
    return value.length <= 200 &&
        /^airpeer:\/\/(?:[\d.]+|\[[\da-f:.]+\]):\d{1,5}\/[\da-f-]{36}\/[\da-f]{32}$/i.test(value);
}
