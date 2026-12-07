/**
 * Canonical SEZS texts. Layouts match the cited encoders field for field.
 * This module does not sign. Signature tails are fixed-length stand-ins
 * so the mesh can carry the right number of bytes.
 *
 * Simulation only.
 */
import { createHash } from 'node:crypto';
import {
    BONSAI_PUBLIC_KEY_BYTES,
    BONSAI_SIGNATURE_BYTES,
    CHECKIN_MESSAGE_MAX_LEN,
    ED25519_SIG_BYTES,
    TRANSFER_GIFT_CAPSULE_BYTES,
    TRANSFER_KEM_CAPSULE_BYTES,
} from './sizes';

const CHECKIN_DOMAIN = 'SEZS-USHER-CHECKIN-V1';
const FRAME_DOMAIN = 'SEZS-TICKET-FRAME-V1';

/**
 * `checkin::CONTEXT` on zigner `sezs/bonsai-usher-checkin` (`0ac6daa00`).
 * The canonical text is the message. This context is what `verify` binds.
 * A Zcash spend uses `ZCASH/PQ/OUT/...` instead, so the two do not verify
 * as each other.
 */
export const CHECKIN_CONTEXT = new TextEncoder().encode(CHECKIN_DOMAIN);

/**
 * Zakura / zigner `bonsai_pq::frame`: `[context.len() as u8] || context || message`.
 * A context longer than 255 bytes is refused. An empty context is a single
 * `0x00` followed by the message. Returns null on refusal.
 */
export function frameContext(context: Uint8Array, message: Uint8Array): Uint8Array | null {
    if (context.length > 255) return null;
    const out = new Uint8Array(1 + context.length + message.length);
    out[0] = context.length;
    out.set(context, 1);
    out.set(message, 1 + context.length);
    return out;
}

function sameBytes(left: Uint8Array, right: Uint8Array): boolean {
    if (left.length !== right.length) return false;
    for (let i = 0; i < left.length; i++) {
        if (left[i] !== right[i]) return false;
    }
    return true;
}

/**
 * Fill `length` bytes so all 256 values appear.
 * The copied engine skips LZSS when the unique-byte ratio is at least 0.9.
 * A Bonsai signature and an AEAD ciphertext are in that class. A repeated
 * fill is not, and would under-count BLE fragments.
 */
function fillIncompressible(out: Uint8Array, offset: number, length: number): void {
    let x = 0x9e3779b9;
    for (let i = 0; i < length; i++) {
        x = Math.imul(x ^ (x >>> 16), 0x7feb352d);
        x = Math.imul(x ^ (x >>> 15), 0x846ca68b);
        x = (x ^ (x >>> 16)) >>> 0;
        out[offset + i] = x & 0xff;
    }
}

export interface CheckinFields {
    eventId: string;
    publicKey: Uint8Array;
    ticketId: string;
    nonce: number;
}

/** Lowercase hex, same alphabet as `bonsai_pq::checkin::hex_encode`. */
export function hexEncode(bytes: Uint8Array): string {
    let out = '';
    for (let i = 0; i < bytes.length; i++) {
        out += bytes[i].toString(16).padStart(2, '0');
    }
    return out;
}

/**
 * `canonical_checkin` in zigner `rust/bonsai_pq/src/checkin.rs`.
 * Five lines, `\n` between them, no trailing newline.
 */
export function canonicalCheckin(fields: CheckinFields): string {
    const { eventId, publicKey, ticketId, nonce } = fields;
    if (!eventId || eventId.includes('\n') || eventId.includes('\r')) {
        throw new Error('event id');
    }
    if (!ticketId || ticketId.includes('\n') || ticketId.includes('\r')) {
        throw new Error('ticket id');
    }
    if (publicKey.length !== BONSAI_PUBLIC_KEY_BYTES) {
        throw new Error('public key');
    }
    if (!Number.isInteger(nonce) || nonce < 0) {
        throw new Error('nonce');
    }
    const text = [
        CHECKIN_DOMAIN,
        `event: ${eventId}`,
        `usher: ${hexEncode(publicKey)}`,
        `ticket: ${ticketId}`,
        `nonce: ${nonce}`,
    ].join('\n');
    if (text.length > CHECKIN_MESSAGE_MAX_LEN) {
        throw new Error('message too long');
    }
    return text;
}

/** Golden vector from `checkin.rs` tests. Public key is 40 bytes of 0xab. */
export function goldenCheckinText(): string {
    return canonicalCheckin({
        eventId: 'e2e-night',
        publicKey: new Uint8Array(BONSAI_PUBLIC_KEY_BYTES).fill(0xab),
        ticketId: 'ticket-1',
        nonce: 0,
    });
}

export function sha256Hex(bytes: Uint8Array): string {
    return createHash('sha256').update(bytes).digest('hex');
}

/**
 * Bytes carried on the mesh: unframed message || public key || signature.
 *
 * `sign_checkin` returns `Checkin.message` as the unframed canonical text.
 * The signature covers `frame(CHECKIN_CONTEXT, text)`, not that text.
 * No GATT schema for this triple exists in the tree yet. The concatenation
 * order is fixed by the two constant tail lengths so a receiver can split
 * it without an extra header. The signature bytes are a stand-in of the
 * right length. This does not produce a Bonsai signature. The 40-byte key
 * is the layout fixture from `checkin.rs` (40 × `0xab`). It is not a key
 * derived from `ZIGNER-BONSAI-*` or the older `SEZS-BONSAI-*` labels.
 */
export function checkinBundle(message: string, publicKey: Uint8Array): Uint8Array {
    const msg = new TextEncoder().encode(message);
    if (publicKey.length !== BONSAI_PUBLIC_KEY_BYTES) {
        throw new Error('public key');
    }
    const out = new Uint8Array(msg.length + BONSAI_PUBLIC_KEY_BYTES + BONSAI_SIGNATURE_BYTES);
    out.set(msg, 0);
    out.set(publicKey, msg.length);
    // Stand-in. Length is SIGNATURE_LEN. Not a zpq-sha2-160 signature.
    fillIncompressible(out, msg.length + BONSAI_PUBLIC_KEY_BYTES, BONSAI_SIGNATURE_BYTES);
    return out;
}

export function goldenCheckinBundle(): Uint8Array {
    const pk = new Uint8Array(BONSAI_PUBLIC_KEY_BYTES).fill(0xab);
    return checkinBundle(goldenCheckinText(), pk);
}

export interface ParsedCheckin {
    message: Uint8Array;
    publicKey: Uint8Array;
    signature: Uint8Array;
    text: string;
}

/** Split a bundle. Returns null when the tails are the wrong length or the text is not canonical. */
export function parseCheckinBundle(bytes: Uint8Array): ParsedCheckin | null {
    const tail = BONSAI_PUBLIC_KEY_BYTES + BONSAI_SIGNATURE_BYTES;
    if (bytes.length <= tail) return null;
    const message = bytes.subarray(0, bytes.length - tail);
    const publicKey = bytes.subarray(message.length, message.length + BONSAI_PUBLIC_KEY_BYTES);
    const signature = bytes.subarray(message.length + BONSAI_PUBLIC_KEY_BYTES);
    if (signature.length !== BONSAI_SIGNATURE_BYTES) return null;
    let text: string;
    try {
        text = new TextDecoder('utf-8', { fatal: true }).decode(message);
    } catch {
        return null;
    }
    if (text.includes('\r') || text.endsWith('\n')) return null;
    const lines = text.split('\n');
    if (lines.length !== 5 || lines[0] !== CHECKIN_DOMAIN) return null;
    const usher = lines[2];
    if (!usher.startsWith('usher: ') || usher.length !== 'usher: '.length + BONSAI_PUBLIC_KEY_BYTES * 2) {
        return null;
    }
    if (usher.slice('usher: '.length) !== hexEncode(publicKey)) return null;
    return { message, publicKey, signature, text };
}

/**
 * Bytes `verify` would pass to `zpq_verify`: the zakura frame of `message`.
 * Null when `context` is longer than 255 bytes. The unframed message is
 * not this value. This does not call `zpq_verify`.
 */
export function checkinSignedBytes(message: Uint8Array, context: Uint8Array = CHECKIN_CONTEXT): Uint8Array | null {
    return frameContext(context, message);
}

/**
 * Contract sink for the simulation.
 *
 * The bundle on the radio is the unframed check-in text plus the two tails.
 * Acceptance frames that text the way `bonsai_pq::verify` does
 * (`[len] || context || message`) and accepts only the check-in context.
 * A Zcash spend context, an empty context, or a context that does not fit
 * in the length byte is refused. The raw message is not the signed input.
 * This still does not call `bonsai_verify` or `zpq_verify`.
 */
export function contractAcceptsCheckin(bytes: Uint8Array, context: Uint8Array = CHECKIN_CONTEXT): boolean {
    const parsed = parseCheckinBundle(bytes);
    if (!parsed) return false;
    if (!sameBytes(context, CHECKIN_CONTEXT)) return false;
    const framed = frameContext(context, parsed.message);
    if (!framed || framed.length <= parsed.message.length) return false;
    if (framed[0] !== context.length) return false;
    if (!sameBytes(framed.subarray(1, 1 + context.length), context)) return false;
    if (!sameBytes(framed.subarray(1 + context.length), parsed.message)) return false;
    return true;
}

export interface DoorFrameFields {
    grantHash: string;
    deviceSignPubkey: string;
    eventId: string;
    seq: number;
    ts: number;
    payload: string;
}

function eventTagHex(eventId: string): string {
    const digest = createHash('sha256').update(eventId, 'utf8').digest();
    return digest.subarray(0, 8).toString('hex');
}

/**
 * `encodeFrame` in `apps/sezs/src/ble/messages.mjs` and
 * `crates/sezs-outpost/src/messages.rs`. UTF-8, LF, no trailing newline.
 * The ed25519 signature is not part of the text. Callers append
 * `ED25519_SIG_BYTES` when they need the on-radio size.
 */
export function encodeDoorFrame(fields: DoorFrameFields): string {
    const grantHash = fields.grantHash.trim().toLowerCase();
    const pk = fields.deviceSignPubkey.trim().toLowerCase();
    const tag = eventTagHex(fields.eventId);
    if (!/^[0-9a-f]{64}$/.test(grantHash)) throw new Error('grant_hash');
    if (!/^[0-9a-f]{64}$/.test(pk)) throw new Error('device_sign_pubkey');
    if (!fields.eventId) throw new Error('event');
    if (!/^[0-9a-f]{16}$/.test(tag)) throw new Error('event_tag');
    if (!Number.isInteger(fields.seq) || fields.seq < 1) throw new Error('seq');
    if (!Number.isFinite(fields.ts) || fields.ts <= 0) throw new Error('ts');
    const body = fields.payload.trim();
    if (!/^sezs3[0-9a-z]+$/i.test(body)) throw new Error('payload');
    return [
        FRAME_DOMAIN,
        `grant_hash: ${grantHash}`,
        `device_sign_pubkey: ${pk}`,
        `event: ${fields.eventId}`,
        `event_tag: ${tag}`,
        `seq: ${fields.seq}`,
        `ts: ${Math.floor(fields.ts)}`,
        `payload: ${body}`,
    ].join('\n');
}

/** Fixed door frame used for sizing. Payload string is the one in `messages.test.mjs`. */
export function sampleDoorFrameText(): string {
    return encodeDoorFrame({
        grantHash: 'ab'.repeat(32),
        deviceSignPubkey: 'cd'.repeat(32),
        eventId: 'e2e-night',
        seq: 1,
        ts: 1_700_000_000,
        payload: 'sezs3qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq',
    });
}

/** Text plus the 64-byte signature slot. The slot is a stand-in, not an ed25519 signature. */
export function doorFrameBundle(text: string = sampleDoorFrameText()): Uint8Array {
    const msg = new TextEncoder().encode(text);
    const out = new Uint8Array(msg.length + ED25519_SIG_BYTES);
    out.set(msg, 0);
    fillIncompressible(out, msg.length, ED25519_SIG_BYTES);
    return out;
}

export type TransferMode = 'gift' | 'kem';

/** Design-doc capsule length. The bytes are a sized stand-in, not an AEAD ciphertext. */
export function transferCapsule(mode: TransferMode): Uint8Array {
    const n = mode === 'gift' ? TRANSFER_GIFT_CAPSULE_BYTES : TRANSFER_KEM_CAPSULE_BYTES;
    const out = new Uint8Array(n);
    out[0] = mode === 'gift' ? 0x01 : 0x02;
    fillIncompressible(out, 1, n - 1);
    return out;
}

export function attWriteCount(byteLength: number, attPayloadBytes: number): number {
    if (byteLength <= 0) return 0;
    if (attPayloadBytes <= 0) throw new Error('att payload');
    return Math.ceil(byteLength / attPayloadBytes);
}
