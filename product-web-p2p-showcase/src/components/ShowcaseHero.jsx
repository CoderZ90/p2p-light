import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
    ArrowDownToLine,
    CodeXml,
    Files,
    Layers,
    ShieldCheck,
    KeyRound,
    Pause,
    Play,
    SunMoon,
} from 'lucide-react';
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
        <div ref={root} className="showcase-intro">
            <section
                id="overview"
                className="intro-grid"
                aria-labelledby="headline"
            >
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
                        Send files between devices on the same network, even
                        without internet.
                    </p>
                    <div className="actions">
                        <a className="button primary" href="#downloads">
                            <ArrowDownToLine />
                            Download Airpeer
                        </a>
                        <a className="button tonal" href={repo}>
                            <CodeXml />
                            View on GitHub
                        </a>
                    </div>
                </div>
                <div className="widget-group">
                    <div className="batch-widget">
                        <Files />
                        <strong>24</strong>
                        <span>files per batch</span>
                    </div>
                    <div className="widget-stream">
                        <Layers />
                        <strong>3 streams</strong>
                        <span>at the same time</span>
                    </div>
                    <div className="widget-pair">
                        <KeyRound />
                        <strong>6 digits</strong>
                        <span>to pair devices</span>
                    </div>
                    <div className="widget-tls">
                        <ShieldCheck />
                        <strong>TLS 1.3</strong>
                        <span>encrypted transfers</span>
                    </div>
                </div>
            </section>
            <figure className="app-cover" data-alternate={alternate}>
                <div className="cover-stage">
                    <img
                        className="cover-dark"
                        src="/assets/discovery-dark.png"
                        alt="Airpeer device discovery in dark mode"
                        width="1841"
                        height="1177"
                    />
                    <img
                        className="cover-light"
                        src="/assets/discovery-light.png"
                        alt="Airpeer device discovery in light mode"
                        width="1790"
                        height="1178"
                    />
                </div>
                <figcaption>
                    <span>Device discovery</span>
                    <div className="cover-controls">
                        <button
                            type="button"
                            aria-label="Switch screenshot appearance"
                            onClick={() => {
                                setAlternate(!alternate);
                                setPaused(true);
                            }}
                        >
                            <SunMoon />
                        </button>
                        {enabled && (
                            <button
                                type="button"
                                aria-label={
                                    paused ? 'Play showcase' : 'Pause showcase'
                                }
                                onClick={() => setPaused(!paused)}
                            >
                                {paused ? <Play /> : <Pause />}
                            </button>
                        )}
                    </div>
                </figcaption>
            </figure>
        </div>
    );
}
