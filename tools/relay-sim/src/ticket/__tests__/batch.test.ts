/**
 * Simulation only. The Bluetooth controller on this machine is off, so
 * these numbers are the copied engine's fragment pacing, not a radio run.
 *
 * Lengths are `SECRET_BATCH_LEN` and `PROOF_BATCH_LEN` from the Rust codec.
 * `SEZS_RELAY_SIM_WRITE=1` writes `results/ticket-batch.json` and does not
 * touch `docs/relay-sim-results.md`.
 */
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { measureFragments } from '../fragmentation';
import {
    PROOF_BATCH_LEN,
    SECRET_BATCH_LEN,
    incompressible,
    joinTransfers,
    maxEnginePayload,
    measureBatch,
    splitTransfers,
} from '../batch';

const SECRET_RECORD = SECRET_BATCH_LEN - 4;
const PROOF_RECORD = PROOF_BATCH_LEN - 4;
const MIXED_LEN = 4 + PROOF_RECORD + 4 * SECRET_RECORD;

function row(name: string, batch: Uint8Array, scans: number) {
    const pieces = splitTransfers(batch, 1);
    const pieceFragments = pieces.map((piece) => measureFragments(piece, 1).count);
    const air = measureBatch(batch, scans);
    return { name, pieceFragments, ...air };
}

describe('ticket scan batch (simulation)', () => {
    it('cuts the rust batch lengths into engine transfers and labels the airtime as simulation', () => {
        const secretOnly = incompressible(SECRET_BATCH_LEN);
        const proofOnly = incompressible(PROOF_BATCH_LEN);
        const mixed = incompressible(MIXED_LEN);
        const pieces = splitTransfers(proofOnly, 4);
        expect(pieces.length).toBeGreaterThan(1);
        expect(joinTransfers(pieces)).toEqual(proofOnly);

        const rows = [
            row('one-secret', secretOnly, 1),
            row('one-proof', proofOnly, 1),
            row('one-proof-plus-four-secrets', mixed, 5),
        ];
        expect(rows[0]).toMatchObject({
            payloadBytes: 7953,
            pieces: 1,
            fragments: 18,
            simulatedSpanMs: 340,
            attWritesAt20: 398,
        });
        expect(rows[1]).toMatchObject({
            payloadBytes: 124592,
            pieces: 2,
            pieceFragments: [256, 20],
            fragments: 276,
            simulatedSpanMs: 5500,
            attWritesAt20: 6230,
        });
        expect(rows[2]).toMatchObject({
            payloadBytes: 156388,
            pieces: 2,
            pieceFragments: [256, 90],
            fragments: 346,
            simulatedSpanMs: 6900,
            attWritesAt20: 7820,
        });
        for (const air of rows) {
            expect(air.label).toBe('simulation');
            expect(air.interFragmentMs).toBe(20);
            expect(air.simulatedSpanMs).toBe((air.fragments - 1) * 20);
            expect(air.scansPerSimMinute).not.toBeNull();
        }
        expect(maxEnginePayload()).toBe(115872);

        if (process.env.SEZS_RELAY_SIM_WRITE !== '1') return;
        const jsonPath = resolve('results/ticket-batch.json');
        mkdirSync(dirname(jsonPath), { recursive: true });
        const report = {
            generatedAt: new Date().toISOString(),
            label: 'simulation',
            engine: {
                maxPayloadBytes: maxEnginePayload(),
                maxFragmentsPerTransfer: 256,
                interFragmentMs: 20,
                span: '(fragments - 1) * 20 across every piece, with no extra gap between pieces',
                attWrites: 'ceil(payload / 20). Default ATT size. Not an engine run and not a radio run.',
            },
            proofBytes: 116547,
            proofSource: 'circuits/docs/bench/ligerito-tree.json proof_bytes, depth 10',
            lengthsFrom: 'crates/sezs-outpost batch tests SECRET_BATCH_LEN and PROOF_BATCH_LEN',
            radio: {
                measured: false,
                controller: 'BCM_4387',
                state: 'Off',
                address: null,
                discoverable: 'Off',
            },
            zpqVerify: false,
            mobileProvingMs: null,
            rows,
        };
        writeFileSync(jsonPath, `${JSON.stringify(report, null, 2)}\n`);
    });
});
