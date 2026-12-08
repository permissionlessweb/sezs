/**
 * Simulated airtime for a ticket-scan batch.
 *
 * The byte layout lives in `crates/sezs-outpost/src/batch.rs`. The lengths
 * below are the ones those tests assert: one secret batch is 7953 bytes,
 * one proof batch is 124592. A mixed batch is one count plus one proof
 * record and four secret records.
 *
 * The copied engine refuses a transfer above 256 fragments, so a payload
 * is cut into pieces that `measureFragments` accepts. This file does not
 * call `zpq_verify` and it does not sign anything.
 *
 * `seq` is not covered by the wallet message. The spend secret is not a
 * signing key. Nothing here shows that a proof hides that secret.
 *
 * Simulation only.
 */
import { measureFragments } from './fragmentation';
import { attWriteCount } from './frames';
import {
    DEFAULT_ATT_PAYLOAD_BYTES,
    ENGINE_INTER_FRAGMENT_DELAY_MS,
} from './sizes';

/** `SECRET_BATCH_LEN` in the Rust codec. */
export const SECRET_BATCH_LEN = 7953;
/** `PROOF_BATCH_LEN` in the Rust codec. */
export const PROOF_BATCH_LEN = 124592;

const MAX_PIECES = 8;

let cachedMax: number | null = null;

/** Largest payload `measureFragments` still emits. The engine returns none above 256 fragments. */
export function maxEnginePayload(): number {
    if (cachedMax !== null) return cachedMax;
    const fits = (n: number): boolean => measureFragments(incompressible(n), 1).count > 0;
    let lo = 1;
    let hi = 200_000;
    while (lo < hi) {
        const mid = (lo + hi + 1) >> 1;
        if (fits(mid)) lo = mid;
        else hi = mid - 1;
    }
    cachedMax = lo;
    return lo;
}

export function encodePiece(batchId: number, index: number, total: number, data: Uint8Array): Uint8Array {
    if (total <= 0 || total > MAX_PIECES || index >= total) throw new Error('piece');
    const out = new Uint8Array(8 + data.length);
    const view = new DataView(out.buffer);
    view.setUint32(0, batchId, true);
    view.setUint16(4, index, true);
    view.setUint16(6, total, true);
    out.set(data, 8);
    return out;
}

export function splitTransfers(batch: Uint8Array, batchId: number): Uint8Array[] {
    const room = maxEnginePayload() - 8;
    if (room < 1) throw new Error('engine room');
    const total = Math.ceil(batch.length / room);
    if (total > MAX_PIECES) throw new Error('too many pieces');
    const pieces: Uint8Array[] = [];
    for (let index = 0; index < total; index++) {
        const data = batch.subarray(index * room, Math.min(batch.length, (index + 1) * room));
        const piece = encodePiece(batchId, index, total, data);
        if (measureFragments(piece, 1).count === 0) throw new Error('piece refused');
        pieces.push(piece);
    }
    return pieces;
}

export function joinTransfers(pieces: Uint8Array[]): Uint8Array {
    const parts: Uint8Array[] = [];
    let total = -1;
    for (const piece of pieces) {
        const view = new DataView(piece.buffer, piece.byteOffset, piece.byteLength);
        const index = view.getUint16(4, true);
        const n = view.getUint16(6, true);
        if (total === -1) total = n;
        if (n !== total || index !== parts.length) throw new Error('piece order');
        parts.push(piece.subarray(8));
    }
    if (parts.length !== total) throw new Error('piece count');
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const part of parts) {
        out.set(part, at);
        at += part.length;
    }
    return out;
}

export interface BatchAirtime {
    label: 'simulation';
    scans: number;
    payloadBytes: number;
    pieces: number;
    fragments: number;
    /** Engine constant. Not a radio measurement. */
    interFragmentMs: number;
    /** (fragments - 1) * interFragmentMs. The engine paces fragments 20 ms apart. */
    simulatedSpanMs: number;
    scansPerSimMinute: number | null;
    /** ceil(payload / 20). The default ATT size. Not a run of the engine. */
    attWritesAt20: number;
}

export function measureBatch(batch: Uint8Array, scans: number): BatchAirtime {
    const pieces = splitTransfers(batch, 1);
    let fragments = 0;
    for (const piece of pieces) {
        fragments += measureFragments(piece, 1).count;
    }
    const simulatedSpanMs = fragments <= 1 ? 0 : (fragments - 1) * ENGINE_INTER_FRAGMENT_DELAY_MS;
    const scansPerSimMinute = simulatedSpanMs > 0 ? (scans * 60_000) / simulatedSpanMs : null;
    return {
        label: 'simulation',
        scans,
        payloadBytes: batch.length,
        pieces: pieces.length,
        fragments,
        interFragmentMs: ENGINE_INTER_FRAGMENT_DELAY_MS,
        simulatedSpanMs,
        scansPerSimMinute,
        attWritesAt20: attWriteCount(batch.length, DEFAULT_ATT_PAYLOAD_BYTES),
    };
}

/**
 * High-entropy bytes. The copied engine LZSS-compresses a buffer whose
 * unique-byte ratio is under 0.9, which would hide the fragment split.
 */
export function incompressible(n: number, seed = 0x7feb352d): Uint8Array {
    const out = new Uint8Array(n);
    let x = seed >>> 0;
    for (let i = 0; i < n; i++) {
        x = Math.imul(x ^ (x >>> 16), 0x7feb352d);
        x = Math.imul(x ^ (x >>> 15), 0x846ca68b);
        x = (x ^ (x >>> 16)) >>> 0;
        out[i] = x & 255;
    }
    return out;
}
