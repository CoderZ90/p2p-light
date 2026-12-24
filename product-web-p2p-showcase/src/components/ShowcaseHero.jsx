import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ArrowDownToLine, CodeXml, Pause, Play, SunMoon } from 'lucide-react';
import './ShowcaseHero.css';

const words = ['photos.', 'documents.', 'videos.', 'files.'];

export default function ShowcaseHero({ repo }) {
    const [index, setIndex] = useState(0);
    const [alternate, setAlternate] = useState(false);
    const [paused, setPaused] = useState(false);
    const [enabled, setEnabled] = useState(false);
    const [visible, setVisible] = useState(true);
    const root = useRef(null);
    const pill = useRef(null);
    const previousWidth = useRef(0);

    useEffect(() => {
        const motion = matchMedia('(prefers-reduced-motion: reduce)');
        const sync = () => setEnabled(!motion.matches && !document.hidden);
        sync();
        motion.addEventListener('change', sync);
        document.addEventListener('visibilitychange', sync);
        const viewport = new IntersectionObserver(([entry]) =>
            setVisible(entry.isIntersecting),
        );
        viewport.observe(root.current);
        const theme = new MutationObserver(() => setAlternate(false));
        theme.observe(document.documentElement, {
            attributes: true,
            attributeFilter: ['data-theme'],
        });
        return () => {
            motion.removeEventListener('change', sync);
            document.removeEventListener('visibilitychange', sync);
            viewport.disconnect();
            theme.disconnect();
        };
    }, []);

    useEffect(() => {
        if (!enabled || !visible || paused) return;
        const timer = setInterval(() => {
            setIndex((current) => (current + 1) % words.length);
            setAlternate((current) => !current);
        }, 4200);
        return () => clearInterval(timer);
    }, [enabled, visible, paused]);

    useLayoutEffect(() => {
        const tile = pill.current;
        const width = tile.offsetWidth;
        if (
            previousWidth.current &&
            enabled &&
            width !== previousWidth.current
        ) {
            tile.animate(
                [
                    {
                        transform:
                            'scaleX(' + previousWidth.current / width + ')',
                    },
                    { transform: 'scaleX(1)' },
                ],
                {
                    duration: 460,
                    easing: getComputedStyle(tile)
                        .getPropertyValue('--spring')
                        .trim(),
                },
            );
        }
        previousWidth.current = width;
    }, [index, enabled]);

    return (
        <section ref={root} id="overview" className="showcase-intro intro-grid" aria-labelledby="headline">
            <div className="intro-copy">
                <h1 id="headline" aria-label="Share your files.">
                    Share your
                    <br />
                    <span className="word-frame" aria-hidden="true">
                        <i ref={pill} />
                        <b key={index}>{words[index]}</b>
                    </span>
                </h1>
                <p>
                    Send files to nearby devices over the same Wi-Fi or Ethernet network, even without internet.
                </p>
                <div className="actions">
                    <a className="button primary" href="#downloads">
                        <ArrowDownToLine /> Download Airpeer
                    </a>
                    <a className="button tonal" href={repo}>
                        <CodeXml /> View on GitHub
                    </a>
                </div>
            </div>
            <figure className="app-cover" data-alternate={alternate}>
                <div className="cover-scene">
                    <div className="cover-desktop">
                        <img className="cover-dark" src="/assets/transfer-send-dark.webp" width="960" height="680"
                            alt="Airpeer on desktop with Weekend photos.zip ready to send to Pixel 8." />
                        <img className="cover-light" src="/assets/transfer-send-light.webp" width="960" height="680"
                            alt="Airpeer on desktop with Weekend photos.zip ready to send to Pixel 8." loading="lazy" />
                    </div>
                    <img className="cover-phone cover-dark" src="/assets/transfer-receive-dark.webp" width="390" height="720"
                        alt="Airpeer on Android asking the receiver to accept Weekend photos.zip from Studio PC." />
                    <img className="cover-phone cover-light" src="/assets/transfer-receive-light.webp" width="390" height="720"
                        alt="Airpeer on Android asking the receiver to accept Weekend photos.zip from Studio PC." loading="lazy" />
                </div>
                <figcaption>
                    <span>Airpeer on desktop and Android</span>
                    <div className="cover-controls">
                        <button type="button" aria-label="Switch screenshot appearance"
                            onClick={() => {
                                setAlternate(current => !current);
                                setPaused(true);
                            }}>
                            <SunMoon />
                        </button>
                        {enabled && (
                            <button type="button" aria-label={paused ? 'Play showcase' : 'Pause showcase'}
                                onClick={() => setPaused(current => !current)}>
                                {paused ? <Play /> : <Pause />}
                            </button>
                        )}
                    </div>
                </figcaption>
            </figure>
        </section>
    );
}
