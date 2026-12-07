/**
 * Fragment a payload with the copied BitChat FragmentManager.
 * The SEZS bytes are the FILE_TRANSFER payload. The codec also adds its
 * own header and a 64-byte packet signature. Those extra bytes are the
 * engine's, not a SEZS wire field.
 *
 * Simulation only.
 */
import { FragmentManager } from '../simulation/AppLayer/FragmentManager';
import { BinaryProtocol } from '../protocol/BinaryProtocol';
import {
    MessageType,
    createPacket,
    type BitchatPacket,
} from '../protocol/BitchatPacket';
import { SeededRandom } from '../simulation/SeededRandom';
import { ENGINE_FRAGMENT_THRESHOLD } from './sizes';

export interface FragmentMeasurement {
    /** Fragments the engine will emit. 1 means the frame was not split. */
    count: number;
    maxEncodedBytes: number;
    /** Encoded parent size before the split, including BitChat overhead. */
    parentEncodedBytes: number;
}

const SENDER = new Uint8Array(8).fill(0x11);
const RECIPIENT = new Uint8Array(8).fill(0x22);

export function measureFragments(
    payload: Uint8Array,
    seed: number = 1,
    route?: Uint8Array[]
): FragmentMeasurement {
    const packet = createPacket(MessageType.FILE_TRANSFER, SENDER, payload, 7, RECIPIENT, 0);
    packet.version = 2;
    if (route && route.length > 0) packet.route = route;
    // 64-byte packet signature, same width as SecurityManager.signPacket.
    // Last byte 0 keeps MessagePadding.unpad from treating the tail as PKCS#7.
    packet.signature = new Uint8Array(64);
    const encoded = BinaryProtocol.encode(packet, { padding: false });
    const parentEncodedBytes = encoded ? encoded.length : payload.length;
    const fm = new FragmentManager();
    const parts = fm.createFragments(packet, new SeededRandom(seed));
    let maxEncodedBytes = 0;
    for (const part of parts) {
        const wire = BinaryProtocol.encode(part, { padding: false });
        const n = wire ? wire.length : 0;
        if (n > maxEncodedBytes) maxEncodedBytes = n;
    }
    return { count: parts.length, maxEncodedBytes, parentEncodedBytes };
}

export function fragmentsFitThreshold(payload: Uint8Array): boolean {
    const measured = measureFragments(payload);
    return measured.count >= 1 && measured.maxEncodedBytes <= ENGINE_FRAGMENT_THRESHOLD;
}

/** Reassemble with the same manager the receivers use. */
export function roundTripPayload(payload: Uint8Array, seed: number = 1): Uint8Array | null {
    const packet: BitchatPacket = createPacket(
        MessageType.FILE_TRANSFER,
        SENDER,
        payload,
        7,
        RECIPIENT,
        0
    );
    packet.version = 2;
    packet.signature = new Uint8Array(64);
    const fm = new FragmentManager();
    const rng = new SeededRandom(seed);
    const parts = fm.createFragments(packet, rng);
    if (parts.length === 1) return payload;
    const rx = new FragmentManager();
    let restored: BitchatPacket | null = null;
    for (const part of parts) {
        restored = rx.handleFragment(part, 1_000);
    }
    return restored ? restored.payload : null;
}
