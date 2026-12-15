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
        flow: 'to-sender',
        title: 'Find the receiver',
        points: [
            'Airpeer uses UDP multicast and broadcast to find nearby devices.',
            'Use an IP address or scan a connection QR code if the receiver does not appear.',
        ],
    },
    {
        name: 'Pair',
        wire: 'Code check',
        icon: KeyRound,
        direction: ArrowLeftRight,
        flow: 'round-trip',
        title: 'Verify the peer',
        points: [
            'The sender checks the receiver’s certificate before opening an encrypted connection.',
            'On the first transfer, SPAKE2 lets both devices verify the same six digit code without sending the code itself.',
        ],
    },
    {
        name: 'Approve',
        wire: 'File offer',
        icon: FileCheck,
        direction: ArrowLeftRight,
        flow: 'round-trip',
        title: 'Ask before sending',
        points: [
            'The sender shares the file names and sizes before uploading their contents.',
            'The receiver must accept the offer, even if the devices are already paired.',
        ],
    },
    {
        name: 'Transfer',
        wire: 'File data',
        icon: Files,
        direction: ArrowRight,
        title: 'Stream the files',
        points: [
            'Airpeer streams files over TLS 1.3 in batches of up to 24, with up to three files moving at once.',
            'If a paired transfer reconnects in time, it can continue from the last verified chunk.',
        ],
    },
    {
        name: 'Confirm',
        wire: 'Save confirmation',
        icon: CheckCheck,
        direction: ArrowLeft,
        flow: 'to-sender',
        title: 'Confirm the save',
        points: [
            'The receiver confirms which files it saved.',
            'If the reply gets lost, the sender can ask the receiver for a recent receipt.',
        ],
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
                {stages.map(({ name, wire, flow, direction: Direction }, i) => (
                    <div className="exchange" key={name}>
                        <input
                            type="radio"
                            name="exchange"
                            id={'stage-' + i}
                            defaultChecked={i === 0}
                            aria-controls={'protocol-detail-' + i}
                        />
                        <label htmlFor={'stage-' + i}>
                            <b>{name}</b>
                            <span className="wire">
                                <span
                                    className="wire-track"
                                    data-flow={flow}
                                    aria-hidden="true"
                                />
                                <span>{wire}</span>
                                <Direction />
                            </span>
                        </label>
                    </div>
                ))}
            </div>
            <div className="protocol-details">
                {stages.map(({ name, title, points, icon: Icon }, i) => (
                    <div
                        className="protocol-detail"
                        key={name}
                        id={'protocol-detail-' + i}
                    >
                        <Icon />
                        <div>
                            <h3>{title}</h3>
                            <ul>
                                {points.map((point) => (
                                    <li key={point}>{point}</li>
                                ))}
                            </ul>
                        </div>
                    </div>
                ))}
            </div>
        </fieldset>
    );
}
