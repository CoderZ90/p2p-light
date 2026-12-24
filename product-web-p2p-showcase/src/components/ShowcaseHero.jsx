import { ArrowDownToLine, CodeXml } from 'lucide-react';
import './ShowcaseHero.css';

export default function ShowcaseHero({ repo }) {
    return (
        <section id="overview" className="showcase-intro intro-grid" aria-labelledby="headline">
            <div className="intro-copy">
                <h1 id="headline">
                    Send files to <span className="word-frame">nearby devices.</span>
                </h1>
                <p>
                    Share over the same Wi-Fi or Ethernet network, even without internet.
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
            <figure className="app-cover">
                <div className="cover-desktop">
                    <img className="dark-shot" src="/assets/transfer-send-dark.webp" width="960" height="680"
                        alt="Airpeer on desktop with Weekend photos.zip ready to send to Pixel 8." />
                    <img className="light-shot" src="/assets/transfer-send-light.webp" width="960" height="680"
                        alt="Airpeer on desktop with Weekend photos.zip ready to send to Pixel 8." loading="lazy" />
                </div>
                <img className="cover-phone dark-shot" src="/assets/transfer-receive-dark.webp" width="390" height="720"
                    alt="Airpeer on Android asking the receiver to accept Weekend photos.zip from Studio PC." />
                <img className="cover-phone light-shot" src="/assets/transfer-receive-light.webp" width="390" height="720"
                    alt="Airpeer on Android asking the receiver to accept Weekend photos.zip from Studio PC." loading="lazy" />
            </figure>
        </section>
    );
}
