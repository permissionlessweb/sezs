/**
 * Markdown report for the ticket-mesh scenario pack.
 * Every number is taken from a ScenarioResult. Simulation only.
 */
import type { ScenarioResult } from './run';
import {
    BONSAI_PUBLIC_KEY_BYTES,
    BONSAI_SIGNATURE_BYTES,
    DEFAULT_ATT_PAYLOAD_BYTES,
    DEVICE_ARTIFACT_MESSAGE_BYTES,
    DEVICE_ARTIFACT_PUBLIC_KEY_BYTES,
    DEVICE_ARTIFACT_SIGNATURE_BYTES,
    CHECKIN_FRAME_PREFIX_BYTES,
    ENGINE_ATT_MTU,
    ENGINE_FRAGMENT_THRESHOLD,
    ENGINE_INTER_FRAGMENT_DELAY_MS,
    ENGINE_MAX_FRAGMENT_DATA,
    GUEST_QR_CHAR_BUDGET,
    GUEST_QR_TYPICAL_RAW_BYTES,
    TRANSFER_GIFT_CAPSULE_BYTES,
    TRANSFER_KEM_CAPSULE_BYTES,
    TRANSFER_PLAINTEXT_GA_BYTES,
} from './sizes';
import { attWriteCount, CHECKIN_CONTEXT } from './frames';

function n(value: number | null, digits = 0): string {
    if (value === null || Number.isNaN(value)) return '—';
    if (digits === 0) return String(Math.round(value));
    return value.toFixed(digits);
}

function pct(value: number | null): string {
    if (value === null) return '—';
    return `${Math.round(value * 1000) / 10}%`;
}

function dropSummary(drops: Record<string, number>): string {
    const parts = Object.entries(drops)
        .filter(([, v]) => v > 0)
        .map(([k, v]) => `${k} ${v}`);
    return parts.length ? parts.join(', ') : 'none';
}

export function renderReport(results: ScenarioResult[], generatedAt: string): string {
    const direct = results.find((r) => r.name === 'checkin-direct');
    const sample = direct?.attempts[0];
    const artifactBytes =
        DEVICE_ARTIFACT_MESSAGE_BYTES +
        DEVICE_ARTIFACT_PUBLIC_KEY_BYTES +
        DEVICE_ARTIFACT_SIGNATURE_BYTES;
    const goldenBytes = sample?.payloadBytes ?? 0;

    const lines: string[] = [];
    lines.push('# Ticket BLE mesh relay simulation');
    lines.push('');
    lines.push('**This document is a simulation.** It is not end-to-end evidence,');
    lines.push('not a chain run, and not a Bluetooth hardware run. The radio, the');
    lines.push('uplink, and the contract sink are the copied BitChat simulator plus');
    lines.push('a length check that frames the check-in the way zigner `verify` does.');
    lines.push('`bonsai_verify` and `zpq_verify` do not run here.');
    lines.push('');
    lines.push(`Generated ${generatedAt} by \`npm run ticket\` in \`tools/relay-sim\`.`);
    lines.push('Seed 1337. TX strength pinned at 50 (the engine baseline).');
    lines.push('Android mesh policy. Nodes stand still.');
    lines.push('');
    lines.push('## How an usher signature reaches the contract');
    lines.push('');
    lines.push('1. The guest shows a `sezs3` QR. `guest-qr.mjs` sizes that at');
    lines.push(`   ${GUEST_QR_TYPICAL_RAW_BYTES} raw bytes typical, ${GUEST_QR_CHAR_BUDGET} characters budget.`);
    lines.push('   The QR is the ticket opening. It is not the signature.');
    lines.push('2. The usher phone builds `SEZS-USHER-CHECKIN-V1`');
    lines.push('   (`zigner` `rust/bonsai_pq/src/checkin.rs`: five lines, LF, no');
    lines.push('   trailing newline). The golden text is event `e2e-night`, ticket');
    lines.push('   `ticket-1`, nonce 0, public key 40 bytes of `0xab`. Its SHA-256 is');
    lines.push('   `151d292964b8ed9015a325616e5bb308aff57b45101b79b80ee181513e0e2c67`.');
    lines.push(`3. The signer attaches a ${BONSAI_PUBLIC_KEY_BYTES}-byte public key and a`);
    lines.push(`   ${BONSAI_SIGNATURE_BYTES}-byte signature (\`SIGNATURE_LEN\`).`);
    lines.push('   `sign_checkin` on `0ac6daa00` returns the unframed text as');
    lines.push('   `Checkin.message`. The signature covers');
    lines.push('   `[context.len() as u8] || context || text`, with context');
    lines.push(`   \`SEZS-USHER-CHECKIN-V1\` (${CHECKIN_CONTEXT.length} bytes, length byte`);
    lines.push(`   \`0x${CHECKIN_CONTEXT.length.toString(16)}\`). That prefix is ${CHECKIN_FRAME_PREFIX_BYTES} bytes.`);
    lines.push('   The mesh still carries the unframed \`message || public key || signature\`,');
    lines.push('   because that is the returned message. The signature bytes are a');
    lines.push('   stand-in of that length. No GATT schema for the triple is in the');
    lines.push('   tree yet, so there is no extra header: the two tail lengths are');
    lines.push('   constant. The public key is 40 bytes of `0xab`, the layout fixture');
    lines.push('   in `checkin.rs`. This tree stores no key derived from');
    lines.push('   `SEZS-BONSAI-*` or `ZIGNER-BONSAI-*`, and no seed, so nothing was');
    lines.push('   re-derived.');
    lines.push('4. The phone sends that buffer over BLE. The copied engine');
    lines.push(`   (\`SimulationEngine\` MTU ${ENGINE_ATT_MTU}, \`FragmentManager\` threshold`);
    lines.push(`   ${ENGINE_FRAGMENT_THRESHOLD}, data cap ${ENGINE_MAX_FRAGMENT_DATA}, pace`);
    lines.push(`   ${ENGINE_INTER_FRAGMENT_DELAY_MS} ms) splits the BitChat FILE_TRANSFER`);
    lines.push('   that wraps the buffer. Fragments flood. Each hop applies the');
    lines.push('   engine\'s log-distance path loss (exponent 2.5), building wall loss');
    lines.push('   (15 dB plus material loss), TTL decrement, and FNV-1a packet-id');
    lines.push('   dedupe. A fragment set that is missing a piece is not a check-in.');
    lines.push('5. The relay node is the unicast destination with role `outpost`');
    lines.push('   (sezs-outpost). It reassembles. Guest phones only relay.');
    lines.push('6. If that outpost has an uplink, the simulation adds the scenario\'s');
    lines.push('   uplink delay and may drop the buffer with the scenario\'s uplink');
    lines.push('   loss. That hop is a knob. It is not BLE and it is not a chain.');
    lines.push('7. The contract sink parses the unframed triple, then frames the text');
    lines.push('   the way `bonsai_pq::verify` does. It accepts only');
    lines.push('   `SEZS-USHER-CHECKIN-V1`. A Zcash spend context');
    lines.push('   (`ZCASH/PQ/OUT/test` plus the two context bytes), an empty');
    lines.push('   context, or a context longer than 255 bytes is refused. A buffer');
    lines.push('   that already starts with the frame is not the returned message,');
    lines.push('   so the sink refuses that too. A door frame or a transfer capsule');
    lines.push('   is not a check-in. This is still not `bonsai_verify`.');
    lines.push('');
    lines.push('A signature can cross the room and still miss the contract. That');
    lines.push('happens when the outpost has no uplink, when the uplink drop hits,');
    lines.push('or when the mesh never reassembles the fragments.');
    lines.push('');
    lines.push('## Sizes');
    lines.push('');
    lines.push('| Object | Bytes | Source |');
    lines.push('|---|---:|---|');
    lines.push(`| Bonsai public key | ${BONSAI_PUBLIC_KEY_BYTES} | \`bonsai_pq\` \`PUBLIC_KEY_LEN\` |`);
    lines.push(`| Bonsai signature | ${BONSAI_SIGNATURE_BYTES} | \`bonsai_pq\` \`SIGNATURE_LEN\` |`);
    lines.push(`| Emulator message.bin | ${DEVICE_ARTIFACT_MESSAGE_BYTES} | artifact \`ls\` |`);
    lines.push(`| Emulator public_key.bin | ${DEVICE_ARTIFACT_PUBLIC_KEY_BYTES} | artifact \`ls\` |`);
    lines.push(`| Emulator signature.bin | ${DEVICE_ARTIFACT_SIGNATURE_BYTES} | artifact \`ls\` |`);
    lines.push(`| Emulator triple | ${artifactBytes} | sum of the three files |`);
    lines.push(`| Golden check-in triple in this run | ${goldenBytes} | unframed text + 40 + 7812 |`);
    lines.push(`| Framed signed message | ${goldenBytes ? goldenBytes - BONSAI_PUBLIC_KEY_BYTES - BONSAI_SIGNATURE_BYTES + CHECKIN_FRAME_PREFIX_BYTES : '—'} | length byte + context + unframed text |`);
    lines.push(`| Door frame bundle in this run | ${results.find((r) => r.name === 'door-frame-direct')?.attempts[0]?.payloadBytes ?? '—'} | \`SEZS-TICKET-FRAME-V1\` text + 64-byte sig slot |`);
    lines.push(`| Transfer plaintext, ga + refund token | ${TRANSFER_PLAINTEXT_GA_BYTES} | design doc §5.1 |`);
    lines.push(`| Transfer gift capsule | ${TRANSFER_GIFT_CAPSULE_BYTES} | design doc §5.2 |`);
    lines.push(`| Transfer KEM capsule | ${TRANSFER_KEM_CAPSULE_BYTES} | design doc §5.2 |`);
    lines.push('');
    lines.push('The transfer sizes are the design note\'s formulas. There is no');
    lines.push('shipped capsule encoder in this tree. The door frame layout is the');
    lines.push('shipped `encodeFrame` text. The check-in layout is the shipped');
    lines.push('`canonical_checkin` text. The golden text is 152 bytes, the same');
    lines.push('length as `message.bin`. The artifact file was not opened. The match');
    lines.push('is the length, not the contents.');
    lines.push('');
    lines.push('## Fragmentation');
    lines.push('');
    lines.push('Two different cuts, both labeled:');
    lines.push('');
    lines.push(`- Default ATT payload, from the zigner door note: ${DEFAULT_ATT_PAYLOAD_BYTES} bytes.`);
    lines.push(`  The golden triple would take ${goldenBytes ? attWriteCount(goldenBytes, DEFAULT_ATT_PAYLOAD_BYTES) : '—'} writes`);
    lines.push(`  at that size. The emulator triple (${artifactBytes} bytes) would take`);
    lines.push(`  ${attWriteCount(artifactBytes, DEFAULT_ATT_PAYLOAD_BYTES)} writes. The door note says`);
    lines.push('  the link has to request a large MTU, because 20 bytes fragments even the QR.');
    lines.push(`- Copied engine, the "MTU raised" case this pack actually runs: ATT MTU ${ENGINE_ATT_MTU},`);
    lines.push(`  application frames split above ${ENGINE_FRAGMENT_THRESHOLD} bytes. The count below`);
    lines.push('  includes the BitChat header and its 64-byte packet signature. SEZS does');
    lines.push('  not put that header on the door frame. It is the engine\'s wrapper.');
    lines.push('');
    if (sample) {
        lines.push(`Golden check-in in the engine: parent encoded ${sample.parentEncodedBytes} bytes,`);
        lines.push(`${sample.fragmentCount} fragments, largest encoded fragment ${sample.maxFragmentEncodedBytes} bytes,`);
        lines.push(`pace ${ENGINE_INTER_FRAGMENT_DELAY_MS} ms between fragments.`);
        lines.push('');
    }
    lines.push('## Scenarios');
    lines.push('');
    lines.push('| Scenario | Mesh | Contract | Contract fraction | Mesh p50 ms | Contract p50 ms | Per sim minute | Fragments | Links | Drops |');
    lines.push('|---|---:|---:|---:|---:|---:|---:|---:|---:|---|');
    for (const row of results) {
        const frags = row.attempts[0] ? String(row.attempts[0].fragmentCount) : '—';
        lines.push(
            `| \`${row.name}\` | ${row.checkins === 0 ? '—' : `${row.checkinsOnMesh}/${row.checkins}`} | ${row.checkins === 0 ? '—' : `${row.checkinsAtContract}/${row.checkins}`} | ${pct(row.contractFraction)} | ${n(row.meshLatencyP50Ms)} | ${n(row.contractLatencyP50Ms)} | ${n(row.checkinsPerSimMinute, 1)} | ${frags} | ${row.linksAfterWarmup} | ${dropSummary(row.drops)} |`
        );
    }
    lines.push('');
    lines.push('Mesh is reassembled delivery to the named destination. Contract is');
    lines.push('that delivery plus an uplink plus the check-in layout check.');
    lines.push('Door frames and transfer capsules are not check-ins, so their');
    lines.push('contract columns are empty. Their mesh fate is below.');
    lines.push('');
    lines.push('| Scenario | Kind | Mesh delivered | Latency ms | Hops | Reason |');
    lines.push('|---|---|---:|---:|---:|---|');
    for (const row of results) {
        for (const attempt of row.attempts) {
            if (attempt.kind === 'checkin' && row.attempts.length > 1) continue;
            lines.push(
                `| \`${row.name}\` | ${attempt.kind} | ${attempt.meshDelivered ? 'yes' : 'no'} | ${n(attempt.meshLatencyMs)} | ${n(attempt.hops)} | ${attempt.reason} |`
            );
        }
        if (row.attempts.length > 1 && row.attempts[0].kind === 'checkin') {
            const reasons = new Map<string, number>();
            for (const attempt of row.attempts) {
                reasons.set(attempt.reason, (reasons.get(attempt.reason) ?? 0) + 1);
            }
            const summary = [...reasons.entries()].map(([k, v]) => `${k} ${v}`).join(', ');
            lines.push(`| \`${row.name}\` | check-in x${row.attempts.length} | ${row.checkinsOnMesh} | p50 ${n(row.meshLatencyP50Ms)} |  | ${summary} |`);
        }
    }
    lines.push('');
    lines.push('## Reading the pack');
    lines.push('');
    lines.push('- `checkin-direct` is the door: one usher, one outpost, uplink on.');
    lines.push('- `checkin-wall` puts the engine\'s building material between them.');
    lines.push('- `checkin-three-hop` is relay placement along a line the direct radio cannot cross.');
    lines.push('- `checkin-ttl-1` is that line with the flood stopped early.');
    lines.push('- `checkin-no-relay` is the outpost in the far corner with nobody in between.');
    lines.push('- `checkin-no-uplink` is a healthy BLE hop that never becomes a contract write.');
    lines.push('- `checkin-uplink-loss` keeps BLE healthy and drops the upstream hop with probability 0.5. The fraction in the table is this seed, not a measurement of that probability.');
    lines.push('- `checkin-burst` queues four signatures at once and reports the rate on the simulated clock.');
    lines.push('- `door-frame-direct` is the shipped ticket frame, which is small next to the signature.');
    lines.push('- `transfer-gift` and `transfer-kem` use the design-doc sizes. They end at the other phone.');
    lines.push('');
    lines.push('Per-sim-minute is contract arrivals divided by the simulated span from');
    lines.push('the first send to the last contract time, times 60 seconds. It is not');
    lines.push('a wall-clock benchmark and it is not a chain gas number.');
    lines.push('');
    lines.push('## What this run does not show');
    lines.push('');
    lines.push('- No real radio, no btleplug, no GATT central, no phone.');
    lines.push('- No `bonsai_verify` and no `zpq_verify`. The sink builds the zakura');
    lines.push('  frame and checks the context. It does not check a signature.');
    lines.push('- No derived Bonsai key. The `0xab` key is the layout fixture.');
    lines.push('- No transaction and no chain.');
    lines.push('- No Noise XX framing. The door note wraps ticket bytes in Noise.');
    lines.push('  That overhead is not specified for the Bonsai triple, so it is not added.');
    lines.push('- The BitChat packet header is the engine\'s wrapper. It is not the SEZS frame.');
    lines.push('- Uplink delay is the scenario knob (50 ms unless a scenario says otherwise).');
    lines.push('- `npm test` on Node 26: 154 pass, 3 fail. The failures are');
    lines.push('  `LineOfSight` tests in the copied tree. That file matches upstream');
    lines.push('  `be4efe52`. The ticket tests pass.');
    lines.push('');
    return lines.join('\n');
}
