// Run bun run build, then set AIRPEER_TEST_CHROME to a Chromium executable.
import { spawn } from 'node:child_process';
import { readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const chrome = process.env.AIRPEER_TEST_CHROME;
if (!chrome)
    throw new Error('Set AIRPEER_TEST_CHROME to a Chromium executable.');

const fixture = `dist/airpeer-incoming-test-${process.pid}.html`;
const script = `
<script>
let declines = 0;
let accepted;
let historyReads = 0;
let historyRevision = 1;
let backgroundReceiving = false;
let notificationPermission = false;
const windows = /Windows/i.test(navigator.userAgent);
let sharedFiles = windows ? 1 : 0;
let explorerListener;
let stagedExplorer;
let sendCalls = 0;
let batchDrafts;
let openedHistory;
let checkedLink;
let receiveFolder = null;
let resendRequest;
let cameraCalls = 0;
let capturedJpeg = null;
let savedBatch;
let peerFingerprint = 'fixture';
const sampleConnection = 'airpeer://192.168.1.42:55123/12345678-abcd-4abc-8abc-123456789012/1234567890abcdef1234567890abcdef';
const callbacks = new Map();
let closeListener;
let updateCheck;
let updateChecks = 0;
let windowDestroys = 0;
let tabCapture;
const startTransition = document.startViewTransition?.bind(document);
if (startTransition) {
    document.startViewTransition = options => {
        const transition = startTransition(options);
        if (options?.types?.includes('airpeer-view')) {
            tabCapture = transition.ready.then(() => getComputedStyle(document.documentElement).viewTransitionName);
            tabCapture.catch(() => {});
        }
        return transition;
    };
}
let offer = {
    id: 'incoming', sender: 'Another device', filename: 'test.txt', size: 1,
    files: [{ filename: 'test.txt', size: 1 }], sender_verified: true, can_remember: false,
};
window.isTauri = true;
window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' } },
    transformCallback(callback) {
        const id = callbacks.size + 1;
        callbacks.set(id, callback);
        return id;
    },
    async invoke(command, args) {
        if (command === 'plugin:event|listen' && args.event === 'tauri://close-requested') closeListener = args.handler;
        if (command === 'plugin:window|destroy') windowDestroys++;
        if (command === 'check_update' && !/Android/i.test(navigator.userAgent)) {
            updateChecks++;
            return new Promise((resolve, reject) => { updateCheck = { resolve, reject }; });
        }
        if (command === 'transfer_snapshot') {
            return { code: null, error: null, offer, receiving: null, sending: null,
                notice: null, history_revision: historyRevision };
        }
        if (command === 'discovery_snapshot') {
            return {
                local: { id: 'local', name: 'This device', platform: 'windows', transfer_port: 47733 },
                active: true, error: null,
                peers: [{
                    id: 'other-peer', name: 'Other laptop', platform: 'windows',
                    address: '192.168.1.20', transfer_port: 47733, transfer_fingerprint: 'other', transfer_batch: true,
                }, {
                    id: 'vpn-peer', name: 'VPN laptop', platform: 'windows', via_vpn: true,
                    address: '100.64.1.2', transfer_port: 47733, transfer_fingerprint: peerFingerprint, transfer_batch: true,
                }],
            };
        }
        if (command === 'decide_transfer' && args.accept === false) {
            declines++;
            offer = null;
            return true;
        }
        if (command === 'decide_transfer' && args.accept === true) {
            accepted = args;
            offer = null;
            return true;
        }
        if (command === 'saved_receive_folder') return receiveFolder;
        if (command === 'choose_receive_folder') return receiveFolder = '/fixture/inbox';
        if (command === 'forget_receive_folder') receiveFolder = null;
        if (command === 'stage_history_send') {
            resendRequest = args;
            return { id: 'vpn-peer', name: 'VPN laptop', transfer_batch: true, missing: 1,
                files: [{ id: 'resend-draft', filename: 'report.txt', size: 2 }] };
        }
        if (command === 'transfer_history') {
            historyReads++;
            return { entries: [{
                id: 'received', filename: 'test.txt',
                saved_filename: historyRevision === 2 ? 'test updated (1).txt' : 'test (1).txt',
                saved_directory: 'fixture', size: 1, from: 'Another device', to: 'This device',
                direction: 'received', timestamp: 0,
            }, ...['a', 'b'].map(id => ({
                id, batch_id: 'received-batch', filename: id + '.txt', saved_filename: id + '.txt',
                saved_directory: 'fixture', size: 1, from: 'Another device', to: 'This device',
                direction: 'received', timestamp: 0,
            })), {
                id: 'sent-report', filename: 'report.txt', size: 2, from: 'This device', to: 'VPN laptop',
                direction: 'sent', timestamp: 0, can_resend: true,
            }], error: null };
        }
        if (command === 'paired_devices') return [{ id: 'vpn-peer', name: 'VPN laptop', send: true, receive: false, fingerprint: 'fixture' }];
        if (command === 'export_received_batch') {
            savedBatch = args.batchId;
            return { saved: 1, failed: 1 };
        }
        if (command === 'background_receiving_status') return backgroundReceiving;
        if (command === 'plugin:event|listen' && args.event === 'airpeer-explorer-files') explorerListener = args.handler;
        if (command === 'shared_file_count') return sharedFiles;
        if (command === 'clear_explorer_files') sharedFiles = 0;
        if (command === 'capture_qr_photo') {
            cameraCalls++;
            return capturedJpeg;
        }
        if (command === 'connection_links') {
            return [{ address: '192.168.1.42', adapter: 'Wi-Fi', link: sampleConnection }];
        }
        if (command === 'open_connection_link') {
            checkedLink = args.link;
            return { id: 'vpn-peer', name: 'VPN laptop', transfer_batch: true };
        }
        if (command === 'open_received_file') openedHistory = args.historyId;
        if (command === 'trust_status') return { mode: 'remembered', name: 'VPN laptop' };
        if (command === 'stage_explorer_files') {
            stagedExplorer = args;
            sharedFiles = 0;
            return [{ id: 'explorer-file', filename: 'résumé.txt', size: 5, image: null, text: null, truncated: false }];
        }
        if (command === 'choose_file') {
            batchDrafts = ['sent', 'skipped', 'failed'].map(id => ({
                id, filename: id + '.txt', size: 5, image: null, text: null, truncated: false,
            }));
            return batchDrafts;
        }
        if (command === 'send_file') {
            sendCalls++;
            if (sendCalls === 1) {
                if (args.draftId !== 'sent') throw new Error('Initial draft was lost');
                return { batch: { files: ['sent', 'skipped', 'failed'] } };
            }
            if (args.draftId !== 'failed') throw new Error('Retry would resend a confirmed file');
            return 'sent';
        }
        if (command === 'set_background_receiving') {
            if (args.enabled && !notificationPermission) throw Error('Allow Airpeer notifications in Android settings.');
            backgroundReceiving = args.enabled;
            return backgroundReceiving;
        }
        return null;
    },
};
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const android = /Android/i.test(navigator.userAgent);
const fileAction = android ? 'Save a copy' : 'Show in folder';
const button = name => [...document.querySelectorAll('button')].find(item => item.textContent.trim() === name);
async function waitFor(find) {
    for (let i = 0; i < 70; i++) {
        const found = find();
        if (found) return found;
        await delay(25);
    }
    throw new Error('Timed out waiting for ' + find);
}
window.addEventListener('load', async () => {
    try {
        if (sessionStorage.getItem('verify-monochrome-reload')) {
            await waitFor(() => document.querySelector('.brand-mark'));
            if (document.documentElement.dataset.theme !== 'monochrome' || document.documentElement.dataset.accent !== 'ocean') {
                throw new Error('Theme or accent preference did not survive reload');
            }
            document.documentElement.dataset.test = 'pass';
            return;
        }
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
        await waitFor(() => !dialog.isConnected && declines === 1);
        await delay(600);
        offer = {
            id: 'keep-both', sender: 'Another device', filename: 'test.txt', size: 1,
            files: [{ filename: 'test.txt', size: 1 }], sender_verified: true, can_remember: false,
        };
        const choices = await waitFor(() => document.querySelector('.duplicate-policy:not(.receive-folder)'));
        const radios = [...choices.querySelectorAll('input[type=radio]')];
        if (radios.length !== (android ? 2 : 3)) throw new Error('Duplicate policies are missing');
        const [keep, skip] = radios.slice(-2);
        keep.click();
        if (!keep.checked) throw new Error('Keep both is unavailable');
        skip.click();
        (await waitFor(() => button(android ? 'Accept' : 'Accept and choose folder'))).click();
        if (accepted?.offerId !== 'keep-both' || accepted.skipIdentical !== true || accepted.keepBoth) throw new Error('The incoming choice did not reach the save command');
        await waitFor(() => !document.querySelector('#incoming-title'));
        if (localStorage.getItem('airpeer-duplicate-choice')) throw new Error('One-time choices changed preferences');
        button('Settings').click();
        const duplicateDefault = await waitFor(() => document.querySelector('.settings:not([hidden]) select'));
        duplicateDefault.value = 'skip';
        duplicateDefault.dispatchEvent(new Event('change', { bubbles: true }));
        await waitFor(() => localStorage.getItem('airpeer-duplicate-choice') === 'skip');
        offer = { id: 'remembered-duplicate', sender: 'Another device', filename: 'test.txt', size: 1,
            files: [{ filename: 'test.txt', size: 1 }], sender_verified: true, can_remember: false };
        const remembered = await waitFor(() => document.querySelector('.duplicate-policy:not(.receive-folder)'));
        if (remembered.querySelector('input[type=radio]:checked') !== [...remembered.querySelectorAll('input[type=radio]')].at(-1))
            throw new Error('Duplicate handling was not preselected');
        (await waitFor(() => button('Decline'))).click();
        await waitFor(() => !document.querySelector('#incoming-title'));
        if (!android) {
            (await waitFor(() => button('Choose folder'))).click();
            await waitFor(() => document.querySelector('.settings .receive-folder-path')?.textContent === '/fixture/inbox');
            offer = { id: 'saved-folder', sender: 'Another device', filename: 'test.txt', size: 1,
                files: [{ filename: 'test.txt', size: 1 }], sender_verified: true, can_remember: false };
            (await waitFor(() => button('Accept and save here'))).click();
            await waitFor(() => accepted?.offerId === 'saved-folder' && !document.querySelector('#incoming-title'));
            if (!accepted.useSavedFolder) throw new Error('Remembered folder was not used');
            offer = { id: 'override-folder', sender: 'Another device', filename: 'test.txt', size: 1,
                files: [{ filename: 'test.txt', size: 1 }], sender_verified: true, can_remember: false };
            (await waitFor(() => button('Choose another location'))).click();
            await waitFor(() => accepted?.offerId === 'override-folder' && !document.querySelector('#incoming-title'));
            if (accepted.useSavedFolder || receiveFolder !== '/fixture/inbox') throw new Error('Folder override did not stay one-time');
            button('Forget saved folder').click();
            await waitFor(() => !button('Forget saved folder') && receiveFolder === null);
        } else if (button('Choose folder')) {
            throw new Error('Desktop receive folder control appeared on Android');
        }
        button('Devices').click();
        await waitFor(() => document.querySelector('.workspace:not([hidden])'));
        const vpnPeer = await waitFor(() => document.querySelector('button[aria-label="Send to VPN laptop"]'));
        if (!vpnPeer.closest('li').querySelector('.platform').textContent.includes('VPN') ||
            !button('Direct connection')) throw new Error('VPN peers or the manual fallback are missing');

        button('Settings').click();
        await waitFor(() => document.querySelector('.settings:not([hidden])'));
        if (android) {
            const toggle = await waitFor(() => {
                const control = button('Background receiving');
                return control && !control.disabled && control;
            });
            if (toggle.getAttribute('aria-pressed') !== 'false') throw new Error('Receiving starts enabled');
            toggle.click();
            await waitFor(() => document.querySelector('.toast')?.textContent.includes('Allow Airpeer notifications'));
            if (toggle.getAttribute('aria-pressed') !== 'false') throw new Error('Permission denial enabled receiving');
            notificationPermission = true;
            toggle.click();
            await waitFor(() => toggle.getAttribute('aria-pressed') === 'true');
            backgroundReceiving = false;
            window.dispatchEvent(new Event('focus'));
            await waitFor(() => toggle.getAttribute('aria-pressed') === 'false');
        } else if (button('Background receiving')) {
            throw new Error('Android control appeared on desktop');
        }

        button('Devices').click();
        await waitFor(() => document.querySelector('.workspace:not([hidden])'));
        if (windows) {
            const clear = await waitFor(() => button('Clear shared files'));
            if (!document.body.textContent.includes('1 file shared from File Explorer')) throw new Error('Startup selection was lost');
            clear.click();
            await waitFor(() => !button('Clear shared files'));
            sharedFiles = 1;
            callbacks.get(explorerListener)?.({ event: 'airpeer-explorer-files', id: 1 });
            await waitFor(() => button('Clear shared files'));
            if (stagedExplorer || sendCalls) throw new Error('Explorer selection acted without approval');
            vpnPeer.click();
            const useShared = await waitFor(() => {
                const useFile = button('Use shared file');
                return useFile && !useFile.disabled && useFile;
            });
            useShared.click();
            await waitFor(() => document.querySelector('.preview-heading')?.textContent.includes('résumé.txt'));
            if (stagedExplorer?.peerId !== 'vpn-peer' || sendCalls) throw new Error('Explorer did not populate the chosen recipient queue safely');
            button('Cancel').click();
            await waitFor(() => !document.querySelector('dialog[aria-labelledby="send-title"]'));
        }

        button('Direct connection').click();
        (await waitFor(() => button('Show my addresses and link'))).click();
        (await waitFor(() => button('Show QR code'))).click();
        const qr = await waitFor(() => document.querySelector('.connection-qr img'));
        (await waitFor(() => button('Scan QR code'))).click();
        const picker = await waitFor(() => document.querySelector('.qr-scan input[type=file]'));
        if (android) {
            let pickerClicks = 0;
            picker.addEventListener('click', () => pickerClicks++);
            button('Scan with camera').click();
            await waitFor(() => cameraCalls === 1 && !button('Scan with camera').disabled);
            if (pickerClicks || document.querySelector('.qr-scan input[capture]')) {
                throw new Error('Camera scan opened the image picker');
            }
            if (!document.querySelector('.qr-scan')) throw new Error('Cancel closed the QR scanner');
        }
        const image = await fetch(qr.src).then(response => response.blob());
        if (android) {
            const bitmap = await createImageBitmap(image);
            const canvas = document.createElement('canvas');
            canvas.width = bitmap.width;
            canvas.height = bitmap.height;
            canvas.getContext('2d').drawImage(bitmap, 0, 0);
            bitmap.close();
            capturedJpeg = canvas.toDataURL('image/jpeg').split(',')[1];
            button('Scan with camera').click();
            await waitFor(() => cameraCalls === 2);
        } else {
            const qrFiles = new DataTransfer();
            qrFiles.items.add(new File([image], 'airpeer.gif', { type: 'image/gif' }));
            picker.files = qrFiles.files;
            picker.dispatchEvent(new Event('change', { bubbles: true }));
        }
        await waitFor(() => document.querySelector('#vpn-title')?.parentElement.textContent.includes('QR code read'));
        if (checkedLink !== undefined) throw new Error('Scanning a QR code connected without user confirmation');
        button('Continue to send').click();
        await waitFor(() => document.querySelector('dialog[aria-labelledby="send-title"]'));
        if (checkedLink !== sampleConnection) throw new Error('QR connect did not preserve the pinned link');
        const pickerLayout = await waitFor(() => document.querySelector(android ? '.mobile-picker' : '.drop-zone'));
        if (android ? document.querySelector('.drop-zone') : pickerLayout.offsetHeight < 94)
            throw new Error('Incorrect file picker layout for this platform');
        (await waitFor(() => {
            const choose = button('Choose files');
            return choose && !choose.disabled && choose;
        })).click();
        (await waitFor(() => button('Send 3 files'))).click();
        const retry = await waitFor(() => button('Retry failed files'));
        const results = document.querySelector('.batch-results');
        if (results.children.length !== 3 || !results.textContent.includes('Already present') ||
            !results.textContent.includes('Failed')) throw new Error('The batch result lost file outcomes');
        retry.click();
        (await waitFor(() => button('Done'))).click();
        await waitFor(() => !document.querySelector('dialog[aria-labelledby="send-title"]'));

        button('Settings').click();
        (await waitFor(() => button('Paired devices'))).click();
        (await waitFor(() => button('Nickname'))).click();
        const nickname = await waitFor(() => document.querySelector('.paired-nickname input'));
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(nickname, 'Work laptop');
        nickname.dispatchEvent(new Event('input', { bubbles: true }));
        button('Save nickname').click();
        (await waitFor(() => document.querySelector('button[aria-label="Favorite Work laptop"]'))).click();
        (await waitFor(() => button('Done'))).click();
        await waitFor(() => !document.querySelector('#pairings-title'));
        button('Devices').click();
        await waitFor(() => document.querySelector('.workspace:not([hidden])'));
        const firstPeer = document.querySelector('ul[aria-label="Discovered devices"] > li');
        if (!firstPeer?.querySelector('button[aria-label="Send to Work laptop"]')) throw new Error('Favorite device was not moved to the first row');
        if (!JSON.parse(localStorage.getItem('airpeer-paired-device-preferences'))['vpn-peer'].favorite) throw new Error('Favorite was not saved locally');
        peerFingerprint = 'changed';
        document.dispatchEvent(new Event('visibilitychange'));
        await waitFor(() => document.querySelector('button[aria-label="Send to VPN laptop"]'));
        if (document.querySelector('button[aria-label="Send to Work laptop"]')) throw new Error('An unverified device inherited a trusted nickname');

        button('History').click();
        const search = await waitFor(() => document.querySelector('.history-filters input'));
        const batch = await waitFor(() => document.querySelector('.history-batch summary'));
        batch.click();
        if (android) {
            (await waitFor(() => button('Save batch'))).click();
            await waitFor(() => savedBatch === 'received-batch' && document.querySelector('.toast')?.textContent.includes('Saved 1 of 2 files'));
        } else if (button('Save batch')) {
            throw new Error('Android batch export appeared on desktop');
        }
        if (tabCapture && await tabCapture !== 'none') throw new Error('Tab navigation still captures the whole window');
        if (!android) {
            const beforeResend = sendCalls;
            (await waitFor(() => button('Send again'))).click();
            await waitFor(() => document.querySelector('.preview-heading')?.textContent.includes('report.txt'));
            if (resendRequest?.historyId !== 'sent-report' || resendRequest.batch ||
                sendCalls !== beforeResend) throw new Error('Resend failed to stage for review');
            button('Cancel').click();
            await waitFor(() => !document.querySelector('#send-title'));
        } else if (button('Send again')) {
            throw new Error('Desktop resend appeared on Android');
        }
        const direction = document.querySelector('.history-filters select');
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(search, '(1)');
        search.dispatchEvent(new Event('input', { bubbles: true }));
        direction.value = 'received';
        direction.dispatchEvent(new Event('change', { bubbles: true }));
        await waitFor(() => document.querySelector('button[aria-label="' + fileAction + ' for test (1).txt"]'));
        document.querySelector('button[aria-label="Open test (1).txt"]').click();
        await waitFor(() => openedHistory === 'received');
        button('Devices').click();
        await waitFor(() => !document.querySelector('.history:not([hidden])'));
        button('History').click();
        await waitFor(() => document.querySelector('.history:not([hidden])'));
        const restored = document.querySelector('.history-filters input');
        if (!restored || historyReads !== 1) throw new Error('Reopening unchanged History should show cached rows without another native read');
        const saved = JSON.parse(localStorage.getItem('airpeer-history-filters'));
        if (restored.value !== '(1)' || document.querySelector('.history-filters select').value !== 'received' ||
            saved.search !== '(1)' || saved.direction !== 'received') throw new Error('History did not remember the filters');
        historyRevision++;
        await waitFor(() => document.querySelector('button[aria-label="' + fileAction + ' for test updated (1).txt"]'));
        if (historyReads !== 2) throw new Error('A completed transfer should refresh cached History once');

        if ([...document.querySelectorAll('.toolbar button')].length) throw new Error('Settings controls remained in the toolbar');
        button('Settings').click();
        await waitFor(() => document.querySelector('.settings:not([hidden])'));
        (await waitFor(() => button('Ocean'))).click();
        await waitFor(() => document.documentElement.dataset.accent === 'ocean');
        const logo = document.querySelector('.brand-mark');
        const darkLogo = getComputedStyle(logo).backgroundColor;
        const primaryColor = () => getComputedStyle(document.documentElement).getPropertyValue('--primary').trim();
        const canvasColor = document.createElement('canvas').getContext('2d');
        canvasColor.fillStyle = darkLogo;
        const normalizedLogo = canvasColor.fillStyle;
        canvasColor.fillStyle = primaryColor();
        if (normalizedLogo !== canvasColor.fillStyle || !['#a9d4ff', '#22598a'].includes(normalizedLogo)) {
            throw new Error('Logo did not use the Ocean accent');
        }
        const currentTheme = document.documentElement.dataset.theme;
        const otherTheme = currentTheme === 'dark' ? 'Light theme' : 'Dark theme';
        document.querySelector('button[aria-label="' + otherTheme + '"]').click();
        await waitFor(() => document.documentElement.dataset.theme !== currentTheme);
        if (getComputedStyle(logo).backgroundColor === darkLogo) throw new Error('Logo did not follow the theme');
        const previousTheme = currentTheme === 'dark' ? 'Dark theme' : 'Light theme';
        document.querySelector('button[aria-label="' + previousTheme + '"]').click();
        document.querySelector('button[aria-label="' + otherTheme + '"]').click();
        await delay(550);
        await waitFor(() => document.querySelector('button[aria-label="' + otherTheme + '"][aria-pressed="true"]'));
        const monochrome = document.querySelector('button[aria-label="Black & white theme"]');
        monochrome.click();
        await waitFor(() => document.documentElement.dataset.theme === 'monochrome');
        if (primaryColor() !== '#fff' || button('Ocean')) throw new Error('Monochrome kept a colored accent');
        if (localStorage.getItem('airmesh-theme') !== 'monochrome' ||
            localStorage.getItem('airmesh-accent') !== 'ocean') throw new Error('Appearance preferences were not saved independently');
        if (android && (document.documentElement.clientWidth !== 390 ||
            document.documentElement.scrollWidth !== 390)) throw new Error('Android Settings overflows the mobile viewport');
        if (!android) {
            if (updateChecks !== 0) throw new Error('Desktop checked for updates before close');
            const close = await waitFor(() => callbacks.get(closeListener));
            close({ event: 'tauri://close-requested', id: 1 });
            await waitFor(() => button('Close without updating'));
            close({ event: 'tauri://close-requested', id: 1 });
            if (updateChecks !== 1 || windowDestroys !== 0) throw new Error('Repeated close interrupted the update check');
            updateCheck.reject(new Error('Update check timed out'));
            (await waitFor(() => button('Try again'))).click();
            if (updateChecks !== 2) throw new Error('Retry did not check the updater again');
            updateCheck.resolve('0.1.27');
            await waitFor(() => button('Close and update'));
            if (windowDestroys !== 0) throw new Error('Airpeer closed before showing the update');
            button('Skip and close').click();
            await waitFor(() => windowDestroys === 1);
        }
        sessionStorage.setItem('verify-monochrome-reload', 'true');
        location.reload();
    } catch (error) {
        document.documentElement.dataset.test = String(error);
    }
});
</script>`;
const html = readFileSync('dist/index.html', 'utf8').replaceAll(
    '="/assets/',
    '="./assets/',
);
writeFileSync(fixture, html.replace('<head>', '<head>' + script), {
    flag: 'wx',
});
try {
    for (const [profile, flags, mobile] of [
        ['Desktop', []],
        ['Desktop reduced motion', ['--force-prefers-reduced-motion']],
        [
            'Android layout',
            [
                '--user-agent=Mozilla/5.0 (Linux; Android 14) Mobile Safari/537.36',
            ],
            true,
        ],
    ]) {
        const child = spawn(
            chrome,
            [
                '--headless',
                '--disable-gpu',
                '--allow-file-access-from-files',
                '--remote-debugging-port=0',
                ...flags,
                pathToFileURL(fixture).href,
            ],
            { stdio: ['ignore', 'ignore', 'pipe'] },
        );
        let socket;
        const timeout = AbortSignal.timeout(20000);
        try {
            const port = await new Promise((resolve, reject) => {
                timeout.addEventListener(
                    'abort',
                    () => reject(timeout.reason),
                    { once: true },
                );
                child.once('error', reject);
                child.once('exit', (code) =>
                    reject(new Error('Chromium exited with code ' + code)),
                );
                child.stderr.on('data', (chunk) => {
                    const address = chunk
                        .toString()
                        .match(
                            /DevTools listening on ws:\/\/127\.0\.0\.1:(\d+)/,
                        );
                    if (address) resolve(address[1]);
                });
            });
            const pages = await fetch('http://127.0.0.1:' + port + '/json', {
                signal: timeout,
            }).then((response) => response.json());
            socket = new WebSocket(
                pages.find((page) => page.type === 'page').webSocketDebuggerUrl,
            );
            const result = await new Promise((resolve, reject) => {
                function readResult() {
                    if (socket.readyState !== WebSocket.OPEN || timeout.aborted)
                        return;
                    socket.send(
                        JSON.stringify({
                            id: 1,
                            method: 'Runtime.evaluate',
                            params: {
                                expression:
                                    'document.documentElement?.dataset.test',
                            },
                        }),
                    );
                }
                timeout.addEventListener(
                    'abort',
                    () => reject(timeout.reason),
                    { once: true },
                );
                socket.addEventListener(
                    'error',
                    () => reject(new Error('Cannot connect to Chromium')),
                    { once: true },
                );
                socket.addEventListener('message', (event) => {
                    const message = JSON.parse(event.data);
                    if (message.id === 2) {
                        if (message.error)
                            reject(new Error(message.error.message));
                        else readResult();
                        return;
                    }
                    if (message.id !== 1) return;
                    const value = message.result?.result?.value;
                    if (value) resolve(value);
                    else setTimeout(readResult, 25);
                });
                socket.addEventListener(
                    'open',
                    () => {
                        if (!mobile) return readResult();
                        socket.send(
                            JSON.stringify({
                                id: 2,
                                method: 'Emulation.setDeviceMetricsOverride',
                                params: {
                                    width: 390,
                                    height: 844,
                                    deviceScaleFactor: 1,
                                    mobile: true,
                                },
                            }),
                        );
                    },
                    { once: true },
                );
            });
            if (result !== 'pass')
                throw new Error(
                    profile +
                        ': ' +
                        (result ?? 'Browser did not report a result.'),
                );
            console.log(
                profile +
                    ' passed Settings, duplicate preferences, favorites, QR connect, batch actions, and theme persistence.',
            );
        } finally {
            socket?.close();
            child.kill();
        }
    }
} finally {
    unlinkSync(fixture);
}
