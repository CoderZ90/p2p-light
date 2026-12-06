// Run npm run build, then set AIRPEER_TEST_CHROME to a Chromium executable.
import { execFileSync } from 'node:child_process';
import { readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const chrome = process.env.AIRPEER_TEST_CHROME;
if (!chrome) throw new Error('Set AIRPEER_TEST_CHROME to a Chromium executable.');

const fixture = `dist/airpeer-incoming-test-${process.pid}.html`;
const script = `
<script>
let declines = 0;
let offer = {
    id: 'incoming', sender: 'Another device', filename: 'test.txt', size: 1,
    files: [{ filename: 'test.txt', size: 1 }], sender_verified: true, can_remember: false,
};
window.isTauri = true;
window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' } },
    transformCallback: () => 1,
    async invoke(command, args) {
        if (command === 'transfer_snapshot') {
            return { code: null, error: null, offer, receiving: null, sending: null, notice: null };
        }
        if (command === 'discovery_snapshot') {
            return { local: null, active: true, error: null, peers: [] };
        }
        if (command === 'decide_transfer' && args.accept === false) {
            declines++;
            offer = null;
            return true;
        }
        return null;
    },
};
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
window.addEventListener('load', async () => {
    try {
        let dialog;
        for (let i = 0; i < 20 && !dialog; i++) {
            await delay(25);
            dialog = document.querySelector('dialog[aria-labelledby="incoming-title"]');
        }
        if (!dialog?.open) throw new Error('Incoming offer did not open');
        dialog.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, clientX: 0, clientY: 0 }));
        dialog.dispatchEvent(new MouseEvent('click', { bubbles: true, clientX: 0, clientY: 0 }));
        dialog.dispatchEvent(new Event('cancel', { cancelable: true }));
        await delay(30);
        if (!dialog.open || declines !== 0) throw new Error('The offer was implicitly declined');
        const decline = [...dialog.querySelectorAll('button')].find(button => button.textContent.trim() === 'Decline');
        decline.click();
        await delay(30);
        if (dialog.isConnected || declines !== 1) throw new Error('Explicit decline did not close the offer');
        document.documentElement.dataset.test = 'pass';
    } catch (error) {
        document.documentElement.dataset.test = String(error);
    }
});
</script>`;
const html = readFileSync('dist/index.html', 'utf8').replaceAll('="/assets/', '="./assets/');
writeFileSync(fixture, html.replace('<head>', '<head>' + script), { flag: 'wx' });
try {
    const output = execFileSync(chrome, [
        '--headless', '--disable-gpu', '--allow-file-access-from-files',
        '--force-prefers-reduced-motion', '--virtual-time-budget=3500', '--dump-dom',
        pathToFileURL(fixture).href,
    ], { encoding: 'utf8', timeout: 20000, stdio: ['ignore', 'pipe', 'ignore'] });
    const result = output.match(/<html[^>]+data-test="([^"]+)"/)?.[1];
    if (result !== 'pass') throw new Error(result ?? 'Browser did not report a result.');
    console.log('Backdrop and Escape keep the offer open. Explicit decline closes it.');
} finally {
    unlinkSync(fixture);
}
