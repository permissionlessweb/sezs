import { describe, expect, it } from 'vitest';
import {
    attWriteCount,
    canonicalCheckin,
    contractAcceptsCheckin,
    doorFrameBundle,
    encodeDoorFrame,
    goldenCheckinBundle,
    goldenCheckinText,
    hexEncode,
    parseCheckinBundle,
    sampleDoorFrameText,
    sha256Hex,
    transferCapsule,
} from '../frames';
import { CompressionUtil } from '../../protocol/CompressionUtil';
import { fragmentsFitThreshold, measureFragments, roundTripPayload } from '../fragmentation';
import {
    BONSAI_PUBLIC_KEY_BYTES,
    BONSAI_SIGNATURE_BYTES,
    DEFAULT_ATT_PAYLOAD_BYTES,
    DEVICE_ARTIFACT_MESSAGE_BYTES,
    DEVICE_ARTIFACT_PUBLIC_KEY_BYTES,
    DEVICE_ARTIFACT_SIGNATURE_BYTES,
    ENGINE_FRAGMENT_THRESHOLD,
    TRANSFER_GIFT_CAPSULE_BYTES,
    TRANSFER_KEM_CAPSULE_BYTES,
    TRANSFER_PLAINTEXT_GA_BYTES,
} from '../sizes';

const GOLDEN_SHA =
    '151d292964b8ed9015a325616e5bb308aff57b45101b79b80ee181513e0e2c67';

describe('check-in bytes match the zigner encoder', () => {
    it('locks the golden text and its SHA-256', () => {
        const text = goldenCheckinText();
        expect(text.startsWith('SEZS-USHER-CHECKIN-V1\n')).toBe(true);
        expect(text.endsWith('\n')).toBe(false);
        expect(text.includes('\r')).toBe(false);
        expect(sha256Hex(new TextEncoder().encode(text))).toBe(GOLDEN_SHA);
        expect(text).toBe(
            [
                'SEZS-USHER-CHECKIN-V1',
                'event: e2e-night',
                `usher: ${'ab'.repeat(40)}`,
                'ticket: ticket-1',
                'nonce: 0',
            ].join('\n')
        );
    });

    it('puts the 40-byte key and the 7812-byte tail on the message', () => {
        const bundle = goldenCheckinBundle();
        const text = new TextEncoder().encode(goldenCheckinText());
        expect(bundle.length).toBe(text.length + BONSAI_PUBLIC_KEY_BYTES + BONSAI_SIGNATURE_BYTES);
        const parsed = parseCheckinBundle(bundle);
        expect(parsed).not.toBeNull();
        expect(parsed!.publicKey.length).toBe(40);
        expect(parsed!.signature.length).toBe(7812);
        expect(hexEncode(parsed!.publicKey)).toBe('ab'.repeat(40));
        expect(contractAcceptsCheckin(bundle)).toBe(true);
        expect(contractAcceptsCheckin(bundle.subarray(0, bundle.length - 1))).toBe(false);
    });

    it('records the emulator artifact sizes next to the golden triple', () => {
        expect(DEVICE_ARTIFACT_PUBLIC_KEY_BYTES).toBe(BONSAI_PUBLIC_KEY_BYTES);
        expect(DEVICE_ARTIFACT_SIGNATURE_BYTES).toBe(BONSAI_SIGNATURE_BYTES);
        expect(DEVICE_ARTIFACT_MESSAGE_BYTES).toBe(152);
        const golden = goldenCheckinBundle().length - BONSAI_PUBLIC_KEY_BYTES - BONSAI_SIGNATURE_BYTES;
        // Same fragment regime: both messages are far below the 469-byte data cap.
        expect(Math.abs(golden - DEVICE_ARTIFACT_MESSAGE_BYTES)).toBeLessThan(16);
    });

    it('rejects a door frame and a truncated key as a check-in', () => {
        expect(contractAcceptsCheckin(doorFrameBundle())).toBe(false);
        expect(() =>
            canonicalCheckin({
                eventId: 'e',
                publicKey: new Uint8Array(32),
                ticketId: 't',
                nonce: 1,
            })
        ).toThrow();
    });
});

describe('door frame and transfer sizes', () => {
    it('encodes the shipped ticket-frame text', () => {
        const text = sampleDoorFrameText();
        expect(text.startsWith('SEZS-TICKET-FRAME-V1\n')).toBe(true);
        expect(text.endsWith('\n')).toBe(false);
        const again = encodeDoorFrame({
            grantHash: 'ab'.repeat(32),
            deviceSignPubkey: 'cd'.repeat(32),
            eventId: 'e2e-night',
            seq: 1,
            ts: 1_700_000_000,
            payload: 'sezs3qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq',
        });
        expect(again).toBe(text);
        const bundle = doorFrameBundle(text);
        expect(bundle.length).toBe(new TextEncoder().encode(text).length + 64);
    });

    it('uses the design-doc transfer formulas', () => {
        expect(1 + 1 + 8 + 32 + 32 + 16 + 4).toBe(TRANSFER_PLAINTEXT_GA_BYTES);
        expect(1 + 1 + 8 + 16 + 12 + (TRANSFER_PLAINTEXT_GA_BYTES + 16)).toBe(TRANSFER_GIFT_CAPSULE_BYTES);
        expect(TRANSFER_GIFT_CAPSULE_BYTES + 1120).toBe(TRANSFER_KEM_CAPSULE_BYTES);
        expect(transferCapsule('gift').length).toBe(148);
        expect(transferCapsule('kem').length).toBe(1268);
        expect(transferCapsule('kem')[0]).toBe(0x02);
    });
});

describe('BLE fragmentation of the signature', () => {
    it('splits the check-in and keeps every encoded fragment within 512 bytes', () => {
        const bundle = goldenCheckinBundle();
        const measured = measureFragments(bundle);
        // A repeated fill would LZSS-compress and hide the 7.8 KB split.
        expect(CompressionUtil.shouldCompress(bundle)).toBe(false);
        expect(measured.parentEncodedBytes).toBeGreaterThan(BONSAI_SIGNATURE_BYTES);
        expect(measured.count).toBeGreaterThan(10);
        expect(measured.maxEncodedBytes).toBeLessThanOrEqual(ENGINE_FRAGMENT_THRESHOLD);
        expect(fragmentsFitThreshold(bundle)).toBe(true);
        const restored = roundTripPayload(bundle);
        expect(restored).not.toBeNull();
        expect(restored!.length).toBe(bundle.length);
        for (let i = 0; i < bundle.length; i++) {
            if (restored![i] !== bundle[i]) throw new Error(`byte ${i}`);
        }
    });

    it('counts default 20-byte ATT writes from the documented payload size', () => {
        const n = goldenCheckinBundle().length;
        expect(attWriteCount(n, DEFAULT_ATT_PAYLOAD_BYTES)).toBe(Math.ceil(n / 20));
        expect(attWriteCount(n, DEFAULT_ATT_PAYLOAD_BYTES)).toBeGreaterThan(100);
    });
});
