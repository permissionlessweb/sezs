/**
 * Poseidon suite lock for ticket v2.
 *
 * The owner approved the standard halo2_gadgets P128Pow5T3 / host
 * `poseidon_hash_pallas` recommendation in TICKET-V2-SPEC §2.3.
 * Leaf argument order is unchanged: C = Poseidon(ticketSecret, sku, event_id),
 * N = Poseidon(ticketSecret, event_id), parent = Poseidon(left, right).
 *
 * All C / N / root values change when this suite is used. There are no real
 * tickets yet, so the switch is safe. The previous SEZS-custom constants
 * (SHA256("sezs-poseidon-pallas-t3-v1"||i)) must not be used for v2 roots.
 *
 * The JS port lives in poseidon-p128.mjs (round constants + MDS generated from
 * halo2_poseidon), and poseidon.mjs uses the same sponge layout: capacity
 * L<<64 at state[T-1], output state[0]. The invoice commitment and the circuit
 * leaf therefore agree; ticket-v2.test.mjs asserts that parity on every run.
 * The local root publisher records the suite name on each publish.
 */
export const POSEIDON_SUITE = 'P128Pow5T3'
export const POSEIDON_T = 3
export const POSEIDON_ALPHA = 5
export const POSEIDON_RF = 8
export const POSEIDON_RP = 56
export const TREE_DEPTH = 10
export const ROOT_PUBLISH_MS = 15 * 60 * 1000
