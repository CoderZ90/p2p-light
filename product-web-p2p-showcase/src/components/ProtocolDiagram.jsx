import {
    Laptop,
    Smartphone,
    ArrowRight,
    ArrowLeft,
    ArrowLeftRight,
    Radio,
    KeyRound,
    FileCheck,
    Files,
    CheckCheck,
} from 'lucide-react';

const stages = [
    {
        name: 'Discover',
        wire: 'UDP beacon',
        icon: Radio,
        direction: ArrowLeft,
        title: 'Find the receiver',
        detail: 'Devices announce their presence using UDP multicast and subnet broadcast. The sender discovers the receiver on the LAN.',
    },
    {
        name: 'Pair',
        wire: 'TLS + SPAKE2',
        icon: KeyRound,
        direction: ArrowLeftRight,
        title: 'Verify the peer',
        detail: 'The sender opens a pinned TLS 1.3 connection. On first pairing, both devices prove they know the same six-digit credential using SPAKE2.',
    },
    {
        name: 'Approve',
        wire: 'Offer and ticket',
        icon: FileCheck,
        direction: ArrowLeftRight,
        title: 'Ask before sending',
        detail: 'The sender offers the files inside the encrypted connection. When the receiver approves, it returns an upload ticket to authorize the transfer.',
    },
    {
        name: 'Transfer',
        wire: 'Encrypted streams',
        icon: Files,
        direction: ArrowRight,
        title: 'Stream the files',
        detail: 'A batch can contain up to 24 files. Airpeer sends up to three files concurrently while reporting progress, speed, and estimated time remaining.',
    },
    {
        name: 'Confirm',
        wire: 'Save confirmation',
        icon: CheckCheck,
        direction: ArrowLeft,
        title: 'Confirm the save',
        detail: 'After saving the data, the receiver confirms completion to the sender. The completed transfer appears in local history.',
    },
];

export default function ProtocolDiagram() {
    return (
        <fieldset className="protocol">
            <legend className="sr">Explore the five transfer stages</legend>
            <div className="endpoints">
                <span>
                    <Laptop />
                    Sender
                </span>
                <span>
                    Receiver
                    <Smartphone />
                </span>
            </div>
            <div className="sequence">
                {stages.map(({ name, wire, direction: Direction }, i) => (
                    <div className="exchange" key={name}>
                        <input
                            type="radio"
                            name="exchange"
                            id={'stage-' + i}
                            defaultChecked={i === 0}
                            aria-controls={'protocol-detail-' + i}
                        />
                        <label htmlFor={'stage-' + i}>
                            <span className="stage-number">{i + 1}</span>
                            <b>{name}</b>
                            <span className="wire">
                                <span>{wire}</span>
                                <Direction />
                            </span>
                        </label>
                    </div>
                ))}
            </div>
            {stages.map(({ name, title, detail, icon: Icon }, i) => (
                <div
                    className="protocol-detail"
                    key={name}
                    id={'protocol-detail-' + i}
                >
                    <Icon />
                    <div>
                        <h3>{title}</h3>
                        <p>{detail}</p>
                    </div>
                </div>
            ))}
        </fieldset>
    );
}
