import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { runScenarioPack, scenarioPack } from '../pack';
import { renderReport } from '../report';
import { runTicketScenario } from '../run';

describe('ticket mesh scenarios (simulation)', () => {
    const results = runScenarioPack();
    const byName = new Map(results.map((row) => [row.name, row]));

    it('delivers a direct check-in to the contract sink', () => {
        const row = byName.get('checkin-direct');
        expect(row).toBeTruthy();
        expect(row!.checkins).toBe(1);
        expect(row!.checkinsAtContract).toBe(1);
        expect(row!.contractFraction).toBe(1);
        expect(row!.attempts[0].fragmentCount).toBeGreaterThan(1);
        expect(row!.attempts[0].reason).toBe('contract');
    });

    it('does not treat a far outpost with no relay as a contract write', () => {
        const row = byName.get('checkin-no-relay');
        expect(row!.checkinsAtContract).toBe(0);
        expect(row!.attempts[0].reason).toBe('mesh_incomplete');
    });

    it('keeps a delivered check-in off the contract when the outpost has no uplink', () => {
        const row = byName.get('checkin-no-uplink');
        expect(row!.checkinsOnMesh).toBe(1);
        expect(row!.checkinsAtContract).toBe(0);
        expect(row!.attempts[0].reason).toBe('no_uplink');
    });

    it('is deterministic for the direct door', () => {
        const config = scenarioPack().find((row) => row.name === 'checkin-direct');
        const again = runTicketScenario(config!);
        expect(again.contractFraction).toBe(byName.get('checkin-direct')!.contractFraction);
        expect(again.attempts[0].meshLatencyMs).toBe(byName.get('checkin-direct')!.attempts[0].meshLatencyMs);
        expect(again.attempts[0].fragmentCount).toBe(byName.get('checkin-direct')!.attempts[0].fragmentCount);
    });

    it('writes the simulation report when asked', () => {
        expect(results.every((row) => row.name.length > 0)).toBe(true);
        if (process.env.SEZS_RELAY_SIM_WRITE !== '1') return;
        const generatedAt = new Date().toISOString();
        const markdown = renderReport(results, generatedAt);
        expect(markdown.toLowerCase()).toContain('simulation');
        const jsonPath = resolve('results/ticket-mesh.json');
        const docPath = resolve('../../docs/relay-sim-results.md');
        mkdirSync(dirname(jsonPath), { recursive: true });
        writeFileSync(jsonPath, `${JSON.stringify({ generatedAt, label: 'simulation', results }, null, 2)}\n`);
        writeFileSync(docPath, markdown);
        expect(readFileSync(docPath, 'utf8')).toContain('checkin-direct');
    });
});
