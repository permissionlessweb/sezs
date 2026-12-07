/**
 * One ticket-mesh scenario on the copied simulation engine.
 *
 * Path modeled here:
 *   usher phone --BLE fragments--> guest phones (relays)
 *   --BLE--> sezs-outpost role --uplink parameter--> contract sink
 *
 * The uplink is not BLE and not a chain. Loss and delay there are
 * scenario knobs. The contract sink checks the bundle shape only.
 *
 * Simulation only.
 */
import { SimulationEngine } from '../simulation/SimulationEngine';
import { BitchatPerson, MovementMode } from '../simulation/BitchatPerson';
import { BitchatDevice, PowerMode } from '../simulation/BitchatDevice';
import { BitchatAppSimulator } from '../simulation/AppLayer/BitchatAppSimulator';
import { createMeshPolicy } from '../simulation/AppLayer/MeshPolicy';
import { Material, type EnvironmentData } from '../simulation/environment/types';
import { SeededRandom } from '../simulation/SeededRandom';
import { hexToBytes } from '../protocol/BitchatPacket';
import { measureFragments } from './fragmentation';
import {
    attWriteCount,
    checkinBundle,
    contractAcceptsCheckin,
    doorFrameBundle,
    goldenCheckinText,
    transferCapsule,
    type TransferMode,
} from './frames';
import { BONSAI_PUBLIC_KEY_BYTES, DEFAULT_ATT_PAYLOAD_BYTES } from './sizes';

export type NodeRole = 'usher' | 'guest' | 'outpost';
export type PayloadKind = 'checkin' | 'door' | 'transfer-gift' | 'transfer-kem';

export interface NodeSpec {
    id: string;
    role: NodeRole;
    x: number;
    y: number;
    /** Outpost flag. Guests and ushers never uplink. */
    hasUplink?: boolean;
}

export interface SendSpec {
    from: string;
    to: string;
    kind: PayloadKind;
    /** Simulated milliseconds to advance after this send is queued. */
    gapMs: number;
}

export interface ScenarioConfig {
    name: string;
    /** What the scenario is varying. Printed in the report. */
    question: string;
    seed: number;
    nodes: NodeSpec[];
    /** Place the engine's building material between x=4 and x=6. */
    wall: boolean;
    maxTtl: number;
    warmupMs: number;
    drainMs: number;
    sends: SendSpec[];
    /** Probability the upstream hop drops a mesh-delivered check-in. 0 keeps it. */
    uplinkLoss: number;
    /** Added to mesh delivery time when the uplink keeps the check-in. A knob, not a measurement. */
    uplinkDelayMs: number;
}

export interface AttemptResult {
    kind: PayloadKind;
    from: string;
    to: string;
    payloadBytes: number;
    rawAttWritesAtDefault20: number;
    fragmentCount: number;
    maxFragmentEncodedBytes: number;
    parentEncodedBytes: number;
    originatedAtMs: number;
    meshDelivered: boolean;
    meshDeliveredAtMs: number | null;
    meshLatencyMs: number | null;
    hops: number | null;
    uplinkKept: boolean;
    contractAccepted: boolean;
    contractAtMs: number | null;
    reason: string;
}

export interface ScenarioResult {
    name: string;
    question: string;
    seed: number;
    maxTtl: number;
    wall: boolean;
    uplinkLoss: number;
    uplinkDelayMs: number;
    nodeCount: number;
    linksAfterWarmup: number;
    attempts: AttemptResult[];
    checkins: number;
    checkinsOnMesh: number;
    checkinsAtContract: number;
    contractFraction: number | null;
    meshLatencyP50Ms: number | null;
    contractLatencyP50Ms: number | null;
    checkinsPerSimMinute: number | null;
    packetsSent: number;
    wireBytesSent: number;
    drops: Record<string, number>;
}

function payloadFor(kind: PayloadKind): Uint8Array {
    if (kind === 'checkin') {
        const pk = new Uint8Array(BONSAI_PUBLIC_KEY_BYTES).fill(0xab);
        return checkinBundle(goldenCheckinText(), pk);
    }
    if (kind === 'door') return doorFrameBundle();
    const mode: TransferMode = kind === 'transfer-gift' ? 'gift' : 'kem';
    return transferCapsule(mode);
}

function nearestRank(samples: number[], q: number): number | null {
    if (samples.length === 0) return null;
    const sorted = [...samples].sort((a, b) => a - b);
    const idx = Math.min(sorted.length - 1, Math.max(0, Math.ceil(q * sorted.length) - 1));
    return sorted[idx];
}

const WALL: EnvironmentData = {
    bounds: {
        center: { lat: 0, lng: 0 },
        minLat: -1,
        maxLat: 1,
        minLng: -1,
        maxLng: 1,
        localBounds: { minX: -50, minY: -50, maxX: 50, maxY: 50 },
    },
    buildings: [
        {
            id: 'door-wall',
            material: Material.BUILDING,
            vertices: [
                { x: 4, y: -8 },
                { x: 6, y: -8 },
                { x: 6, y: 8 },
                { x: 4, y: 8 },
            ],
            bounds: { minX: 4, minY: -8, maxX: 6, maxY: 8 },
        },
    ],
};

export function runTicketScenario(config: ScenarioConfig): ScenarioResult {
    const engine = new SimulationEngine({ seed: config.seed });
    if (config.wall) engine.environment.loadFromData(WALL);

    const policy = createMeshPolicy('android', { maxTtl: config.maxTtl });
    const sims = new Map<string, BitchatAppSimulator>();
    const roles = new Map<string, NodeSpec>();

    for (const node of config.nodes) {
        const dev = BitchatDevice.createRandom(engine.rng);
        dev.nickname = node.id;
        dev.powerMode = PowerMode.PERFORMANCE;
        dev.alwaysScan = true;
        dev.wifiAwareEnabled = false;
        // Pin TX power so placement, not a random radio, is the variable.
        dev.bluetoothStrength = 50;
        const sim = new BitchatAppSimulator(dev, policy);
        dev.setAppSimulator(sim);
        const person = new BitchatPerson(node.id, { x: node.x, y: node.y }, dev);
        person.mode = MovementMode.STILL;
        engine.addPerson(person);
        sims.set(node.id, sim);
        roles.set(node.id, node);
    }

    engine.runFor(config.warmupMs, 50);
    const linksAfterWarmup = engine.getAllConnections().length;

    const uplinkRng = new SeededRandom((config.seed ^ 0x51e25) >>> 0);
    const pending: Array<AttemptResult & { packetId: string; toPeer: string; bytes: Uint8Array }> = [];

    for (const send of config.sends) {
        const from = sims.get(send.from);
        const to = sims.get(send.to);
        const toRole = roles.get(send.to);
        if (!from || !to || !toRole) throw new Error(`bad send ${send.from}->${send.to}`);
        const bytes = payloadFor(send.kind);
        const path = from.meshGraph.getShortestPath(
            from.device.peerIDHex,
            to.device.peerIDHex,
            from.policy.maxSourceRouteHops
        );
        const route = path && path.length >= 3 ? path.slice(1, -1).map((hex) => hexToBytes(hex, 8)) : undefined;
        const measured = measureFragments(bytes, config.seed, route);
        const uplinkKept = send.kind === 'checkin' ? uplinkRng.next() >= config.uplinkLoss : false;
        const packetId = from.sendFile(bytes, to.device.peerIDHex);
        pending.push({
            packetId,
            toPeer: to.device.peerIDHex,
            bytes,
            kind: send.kind,
            from: send.from,
            to: send.to,
            payloadBytes: bytes.length,
            rawAttWritesAtDefault20: attWriteCount(bytes.length, DEFAULT_ATT_PAYLOAD_BYTES),
            fragmentCount: measured.count,
            maxFragmentEncodedBytes: measured.maxEncodedBytes,
            parentEncodedBytes: measured.parentEncodedBytes,
            originatedAtMs: engine.simTimeMs,
            meshDelivered: false,
            meshDeliveredAtMs: null,
            meshLatencyMs: null,
            hops: null,
            uplinkKept,
            contractAccepted: false,
            contractAtMs: null,
            reason: 'pending',
        });
        if (send.gapMs > 0) engine.runFor(send.gapMs, 50);
    }
    engine.runFor(config.drainMs, 50);

    const attempts: AttemptResult[] = pending.map((row) => {
        const tracked = engine.telemetry.getTrackedMessage(row.packetId);
        const delivery = tracked?.deliveries.get(row.toPeer);
        const toRole = roles.get(row.to)!;
        const meshDelivered = Boolean(delivery);
        let reason = 'mesh_incomplete';
        let contractAccepted = false;
        let contractAtMs: number | null = null;
        if (meshDelivered && delivery) {
            if (row.kind !== 'checkin') {
                reason = 'mesh_only';
            } else if (!toRole.hasUplink) {
                reason = 'no_uplink';
            } else if (!row.uplinkKept) {
                reason = 'uplink_lost';
            } else if (!contractAcceptsCheckin(row.bytes)) {
                reason = 'contract_rejected';
            } else {
                reason = 'contract';
                contractAccepted = true;
                contractAtMs = delivery.deliveredAtMs + config.uplinkDelayMs;
            }
        }
        return {
            kind: row.kind,
            from: row.from,
            to: row.to,
            payloadBytes: row.payloadBytes,
            rawAttWritesAtDefault20: row.rawAttWritesAtDefault20,
            fragmentCount: row.fragmentCount,
            maxFragmentEncodedBytes: row.maxFragmentEncodedBytes,
            parentEncodedBytes: row.parentEncodedBytes,
            originatedAtMs: row.originatedAtMs,
            meshDelivered,
            meshDeliveredAtMs: delivery ? delivery.deliveredAtMs : null,
            meshLatencyMs: delivery ? delivery.latencyMs : null,
            hops: delivery ? delivery.hops : null,
            uplinkKept: row.uplinkKept,
            contractAccepted,
            contractAtMs,
            reason,
        };
    });

    const checkinRows = attempts.filter((a) => a.kind === 'checkin');
    const checkins = checkinRows.length;
    const checkinsOnMesh = checkinRows.filter((a) => a.meshDelivered).length;
    const checkinsAtContract = checkinRows.filter((a) => a.contractAccepted).length;
    const meshLat = checkinRows.map((a) => a.meshLatencyMs).filter((n): n is number => n !== null);
    const contractLat = checkinRows
        .filter((a) => a.contractAccepted && a.contractAtMs !== null)
        .map((a) => (a.contractAtMs as number) - a.originatedAtMs);
    const arrived = checkinRows.filter((a) => a.contractAtMs !== null);
    let checkinsPerSimMinute: number | null = null;
    // One arrival makes this the reciprocal of latency. Report a rate only for a burst.
    if (checkins >= 2 && arrived.length > 0) {
        const start = Math.min(...checkinRows.map((a) => a.originatedAtMs));
        const end = Math.max(...arrived.map((a) => a.contractAtMs as number));
        const span = end - start;
        if (span > 0) checkinsPerSimMinute = (arrived.length / span) * 60_000;
    }

    const snap = engine.telemetry.getSnapshot(engine.simTimeMs);
    return {
        name: config.name,
        question: config.question,
        seed: config.seed,
        maxTtl: config.maxTtl,
        wall: config.wall,
        uplinkLoss: config.uplinkLoss,
        uplinkDelayMs: config.uplinkDelayMs,
        nodeCount: config.nodes.length,
        linksAfterWarmup,
        attempts,
        checkins,
        checkinsOnMesh,
        checkinsAtContract,
        contractFraction: checkins === 0 ? null : checkinsAtContract / checkins,
        meshLatencyP50Ms: nearestRank(meshLat, 0.5),
        contractLatencyP50Ms: nearestRank(contractLat, 0.5),
        checkinsPerSimMinute,
        packetsSent: snap.packetsSent,
        wireBytesSent: snap.wireBytesSent,
        drops: { ...snap.drops },
    };
}
