/**
 * Scenario pack for the ticket BLE mesh simulation.
 * Simulation only. Numbers come from `runTicketScenario`.
 */
import { runTicketScenario, type NodeSpec, type ScenarioConfig, type ScenarioResult } from './run';

const SEED = 1337;
const WARMUP_MS = 4_000;
const DRAIN_MS = 8_000;
const UPLINK_DELAY_MS = 50;

const doorPair = (uplink: boolean): NodeSpec[] => [
    { id: 'usher-1', role: 'usher', x: 0, y: 0 },
    { id: 'outpost-door', role: 'outpost', x: 8, y: 0, hasUplink: uplink },
];

const threeHop: NodeSpec[] = [
    { id: 'usher-1', role: 'usher', x: 0, y: 0 },
    { id: 'guest-a', role: 'guest', x: 40, y: 0 },
    { id: 'guest-b', role: 'guest', x: 80, y: 0 },
    { id: 'outpost-far', role: 'outpost', x: 120, y: 0, hasUplink: true },
];

function checkin(name: string, question: string, extra: Partial<ScenarioConfig> & Pick<ScenarioConfig, 'nodes'>): ScenarioConfig {
    return {
        name,
        question,
        seed: SEED,
        wall: false,
        maxTtl: 7,
        warmupMs: WARMUP_MS,
        drainMs: DRAIN_MS,
        sends: [{ from: 'usher-1', to: extra.nodes.find((n) => n.role === 'outpost')!.id, kind: 'checkin', gapMs: 0 }],
        uplinkLoss: 0,
        uplinkDelayMs: UPLINK_DELAY_MS,
        ...extra,
    };
}

export function scenarioPack(): ScenarioConfig[] {
    return [
        checkin(
            'checkin-direct',
            'Usher 8 m from an outpost that has an uplink. One check-in, TTL 7, clear air.',
            { nodes: doorPair(true) }
        ),
        checkin(
            'checkin-wall',
            'Same 8 m pair with a building across the path (engine wall loss and material loss).',
            { nodes: doorPair(true), wall: true }
        ),
        checkin(
            'checkin-three-hop',
            'Usher, two guest relays, outpost. 40 m spacing so the ends are not in BLE range.',
            { nodes: threeHop }
        ),
        checkin(
            'checkin-ttl-1',
            'Same three-hop line with max TTL 1.',
            { nodes: threeHop, maxTtl: 1 }
        ),
        checkin(
            'checkin-no-relay',
            'Usher and outpost 200 m apart, no guest relay, TTL 7.',
            {
                nodes: [
                    { id: 'usher-1', role: 'usher', x: 0, y: 0 },
                    { id: 'outpost-corner', role: 'outpost', x: 200, y: 0, hasUplink: true },
                ],
            }
        ),
        checkin(
            'checkin-no-uplink',
            'Direct 8 m mesh, but the outpost has no upstream uplink.',
            { nodes: doorPair(false) }
        ),
        {
            name: 'checkin-uplink-loss',
            question: 'Eight direct check-ins. The mesh is intact. The uplink drops each one with probability 0.5.',
            seed: SEED,
            nodes: doorPair(true),
            wall: false,
            maxTtl: 7,
            warmupMs: WARMUP_MS,
            drainMs: DRAIN_MS,
            uplinkLoss: 0.5,
            uplinkDelayMs: UPLINK_DELAY_MS,
            sends: Array.from({ length: 8 }, () => ({
                from: 'usher-1',
                to: 'outpost-door',
                kind: 'checkin' as const,
                gapMs: 400,
            })),
        },
        {
            name: 'checkin-burst',
            question: 'Four check-ins queued in the same tick on the direct 8 m link.',
            seed: SEED,
            nodes: doorPair(true),
            wall: false,
            maxTtl: 7,
            warmupMs: WARMUP_MS,
            drainMs: 12_000,
            uplinkLoss: 0,
            uplinkDelayMs: UPLINK_DELAY_MS,
            sends: Array.from({ length: 4 }, () => ({
                from: 'usher-1',
                to: 'outpost-door',
                kind: 'checkin' as const,
                gapMs: 0,
            })),
        },
        {
            name: 'door-frame-direct',
            question: 'Shipped SEZS-TICKET-FRAME-V1 text plus its 64-byte signature slot, direct 8 m.',
            seed: SEED,
            nodes: doorPair(true),
            wall: false,
            maxTtl: 7,
            warmupMs: WARMUP_MS,
            drainMs: DRAIN_MS,
            uplinkLoss: 0,
            uplinkDelayMs: UPLINK_DELAY_MS,
            sends: [{ from: 'usher-1', to: 'outpost-door', kind: 'door', gapMs: 0 }],
        },
        {
            name: 'transfer-gift',
            question: 'Design gift capsule, 148 bytes, guest to guest. A transfer is not a contract submission.',
            seed: SEED,
            nodes: [
                { id: 'guest-a', role: 'guest', x: 0, y: 0 },
                { id: 'guest-b', role: 'guest', x: 8, y: 0 },
            ],
            wall: false,
            maxTtl: 7,
            warmupMs: WARMUP_MS,
            drainMs: DRAIN_MS,
            uplinkLoss: 0,
            uplinkDelayMs: UPLINK_DELAY_MS,
            sends: [{ from: 'guest-a', to: 'guest-b', kind: 'transfer-gift', gapMs: 0 }],
        },
        {
            name: 'transfer-kem',
            question: 'Design KEM capsule, 1268 bytes, guest to guest. Not a contract submission.',
            seed: SEED,
            nodes: [
                { id: 'guest-a', role: 'guest', x: 0, y: 0 },
                { id: 'guest-b', role: 'guest', x: 8, y: 0 },
            ],
            wall: false,
            maxTtl: 7,
            warmupMs: WARMUP_MS,
            drainMs: DRAIN_MS,
            uplinkLoss: 0,
            uplinkDelayMs: UPLINK_DELAY_MS,
            sends: [{ from: 'guest-a', to: 'guest-b', kind: 'transfer-kem', gapMs: 0 }],
        },
    ];
}

export function runScenarioPack(): ScenarioResult[] {
    return scenarioPack().map((config) => runTicketScenario(config));
}
