import {
    Laptop,
    Smartphone,
    Wifi,
    FileImage,
    Check,
    Radio,
} from 'lucide-react';

export default function TransferIllustration() {
    return (
        <figure
            className="radar"
            role="img"
            aria-label="Example of a photo sent directly from Studio PC to an Android phone over a local network"
        >
            <div className="map" aria-hidden="true">
                <div className="orbits">
                    <i />
                    <i />
                    <i />
                    <i />
                </div>
                <div className="map-top">Local network</div>
                <Wifi className="wifi" />
                <svg
                    className="route"
                    viewBox="0 0 500 340"
                    preserveAspectRatio="none"
                >
                    <path
                        id="photo-route"
                        d="M118 109 C210 109 144 182 249 172 S292 245 386 229"
                    />
                    <g className="file-in-flight">
                        <animateMotion dur="1.5s" begin="0.25s" fill="freeze">
                            <mpath href="#photo-route" />
                        </animateMotion>
                        <rect x="-11" y="-9" width="22" height="18" rx="5" />
                        <path d="m-7 5 5-5 3 2 3-4 4 7" />
                    </g>
                </svg>
                <div className="device laptop">
                    <span>
                        <Laptop />
                    </span>
                    <b>Studio PC</b>
                </div>
                <div className="signal">
                    <Radio />
                </div>
                <div className="device phone">
                    <span>
                        <Smartphone />
                    </span>
                    <b>Android</b>
                </div>
                <div className="receipt">
                    <FileImage />
                    <strong>photo.jpg</strong>
                    <span>
                        <Check /> Sent
                    </span>
                </div>
            </div>
        </figure>
    );
}
