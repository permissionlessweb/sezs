//! Scenario driver for a spawned SEZS e2e env (`SEZS_E2E_CIRCUIT=1`).
//!
//! `prepare` writes real Poseidon commitments and a mode-0600 secrets file.
//! `run` proves those tickets against the paid guest list, publishes the root
//! with a real frost-ed25519 signature, and submits `ConsumeTicket` so the
//! chain's zk-wasmvm verifies the production circuit. Track A calls
//! `ragu_verify`. Track B stores the Flock footer and calls
//! `proof_instance_verify`. Nothing here is stubbed.

mod chain;
mod frost;
mod pq_host;

use chain::Terpd;
use ff::Field;
use pasta_curves::pallas;
use serde_json::{json, Value};
use sezs_circuit_consent_bonsai::{self, TicketKey};
use sezs_circuit_ligerito_tree::{
    build, commitment as b3_commitment, consent_key as b3_consent, derive, digest_bytes,
    event_word, on_chain_ticket, prove, sku_word, verifier_shape, verify, word_bytes, word_of,
    Blake3Tree, Opening, DEPTH as B3_DEPTH,
};
use sezs_circuit_tachyon_pcd::fixture::accumulate_guests;
use sezs_circuit_tachyon_pcd::hash::fp_from_pallas;
use sezs_circuit_tachyon_pcd::TicketWitness;
use sezs_ticket_v2::{
    bundle::{self, ProveInput},
    commitment, consent,
    encode::{domain_fp, event_id_fp, fp_from_le, fp_to_le, sku_fp},
    nullifier, os_rng, GuestTree,
};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let cmd = args.next().unwrap_or_default();
    let rest: Vec<String> = args.collect();
    let result = match cmd.as_str() {
        "prepare" => prepare(&rest),
        "run" => run(&rest),
        _ => Err("usage: circuit-e2e prepare --out DIR --event ID --sku SKU [--n 3] | run --manifest M --secrets S --paid P --leaves L".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("circuit-e2e: {e}");
            ExitCode::from(1)
        }
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Result<&'a str, String> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
        .ok_or_else(|| format!("missing {name}"))
}

fn prepare(args: &[String]) -> Result<(), String> {
    let out = PathBuf::from(flag(args, "--out")?);
    let event = flag(args, "--event")?;
    let sku = flag(args, "--sku")?;
    let n: usize = flag(args, "--n")
        .unwrap_or("3")
        .parse()
        .map_err(|_| "--n is not a number")?;
    if !(1..=8).contains(&n) {
        return Err("--n must be 1..=8 (each guest is a real proof)".into());
    }
    fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let sku_fp = sku_fp(sku)?;
    let event_fp = event_id_fp(event)?;
    let mut rng = os_rng();
    let mut secrets = Vec::with_capacity(n);
    let mut commitments = Vec::with_capacity(n);
    for _ in 0..n {
        let secret = pallas::Base::random(&mut rng);
        let c = commitment(secret, sku_fp, event_fp);
        secrets.push(json!({"secretHex": hex::encode(fp_to_le(&secret))}));
        commitments.push(hex::encode(fp_to_le(&c)));
    }
    write_public(
        &out.join("commitments.json"),
        &json!({"eventId": event, "sku": sku, "commitments": commitments}),
    )?;
    write_private(
        &out.join("secrets.json"),
        &json!({"eventId": event, "sku": sku, "tickets": secrets}),
    )?;
    println!("{}", json!({"commitments": commitments.len(), "dir": out}));
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let manifest_path = PathBuf::from(flag(args, "--manifest")?);
    let secrets_path = PathBuf::from(flag(args, "--secrets")?);
    let paid_path = PathBuf::from(flag(args, "--paid")?);
    let leaves_path = PathBuf::from(flag(args, "--leaves")?);
    let manifest: Value = read_json(&manifest_path)?;
    let secrets: Value = read_json(&secrets_path)?;
    let paid: Value = read_json(&paid_path)?;
    let leaves: Value = read_json(&leaves_path)?;
    let report_path = manifest_path
        .parent()
        .unwrap_or(Path::new("."))
        .join("circuit-report.json");
    match run_inner(&manifest, &secrets, &paid, &leaves) {
        Ok(report) => {
            write_public(&report_path, &report)?;
            println!(
                "circuit-report: {} {}",
                report_path.display(),
                summary(&report)
            );
            if report["ok"] == json!(true) {
                Ok(())
            } else {
                Err(format!("scenario not ok ({})", summary(&report)))
            }
        }
        Err(e) => {
            let report = json!({"schema": "sezs-e2e-circuit/1", "ok": false, "error": e});
            let _ = write_public(&report_path, &report);
            Err(e)
        }
    }
}

fn summary(r: &Value) -> String {
    format!(
        "baseline={} tachyon={} ligerito={}",
        r["variants"]["baseline-halo2"]["status"]
            .as_str()
            .unwrap_or("?"),
        r["variants"]["tachyon-pcd"]["status"]
            .as_str()
            .unwrap_or("?"),
        r["variants"]["ligerito-tree"]["status"]
            .as_str()
            .unwrap_or("?")
    )
}

struct Holder {
    secret: pallas::Base,
    commitment: String,
    index: usize,
}

fn run_inner(
    manifest: &Value,
    secrets: &Value,
    paid: &Value,
    leaves: &Value,
) -> Result<Value, String> {
    let event_id = secrets["eventId"].as_str().ok_or("secrets.eventId")?;
    let sku = secrets["sku"].as_str().ok_or("secrets.sku")?;
    let contract = manifest["contracts"]["event"]
        .as_str()
        .ok_or("manifest.contracts.event")?
        .to_string();
    let terpd = Terpd::from_manifest(manifest)?;
    let cfg = terpd.smart(&contract, &json!({"consume_config": {}}))?;
    let zkid = cfg["zkid"].as_u64().unwrap_or(0);
    if zkid == 0 {
        return Ok(json!({
            "schema": "sezs-e2e-circuit/1",
            "ok": false,
            "status": "blocked",
            "reason": "consume config zkid is 0; SEZS_E2E_CIRCUIT=1 did not upload sezs_consume_v2",
        }));
    }
    let domain = cfg["domain"]
        .as_str()
        .ok_or("consume config has no domain")?;
    let event_fp = event_id_fp(event_id)?;
    let domain_fp = domain_fp(domain);
    let sku_fp = sku_fp(sku)?;
    expect_hex("event_id_fp", &cfg["event_id_fp"], &fp_to_le(&event_fp))?;
    expect_hex("domain_fp", &cfg["domain_fp"], &fp_to_le(&domain_fp))?;
    let door = decode_hex_field(&cfg["door_auth_pubkey"])?;
    if door.is_empty() {
        return Err("door_auth_pubkey is empty; printed consent cannot be checked".into());
    }

    let leaf_hex = string_list(&leaves["leaves"])?;
    let mut fps = Vec::with_capacity(leaf_hex.len());
    for h in &leaf_hex {
        fps.push(fp_from_le(&decode_hex32(h)?)?);
    }
    let tree = GuestTree::from_leaves(fps)?;
    let root_hex = hex::encode(fp_to_le(&tree.root()));
    let server_root = leaves["root"]
        .as_str()
        .unwrap_or("")
        .trim_start_matches("0x")
        .to_ascii_lowercase();
    if !server_root.is_empty() && server_root != root_hex {
        return Err("rebuilt Poseidon root does not match /sezs/v2/leaves".into());
    }

    let secret_rows = secrets["tickets"].as_array().ok_or("secrets.tickets")?;
    let paid_rows = paid["tickets"].as_array().ok_or("paid.tickets")?;
    if secret_rows.len() != paid_rows.len() {
        return Err("paid tickets and secrets differ in length".into());
    }
    let mut holders = Vec::new();
    for (s, p) in secret_rows.iter().zip(paid_rows) {
        let secret = fp_from_le(&decode_hex32(s["secretHex"].as_str().unwrap_or(""))?)?;
        let commitment_hex = hex::encode(fp_to_le(&commitment(secret, sku_fp, event_fp)));
        let got = p["commitment"].as_str().unwrap_or("").to_ascii_lowercase();
        if got != commitment_hex {
            return Err("a paid commitment is not the Poseidon commitment of its secret".into());
        }
        if p["txid"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
        {
            return Err("a paid ticket has no regtest txid".into());
        }
        let index = leaf_hex
            .iter()
            .position(|h| h == &commitment_hex)
            .ok_or("paid commitment is not in the guest list")?;
        holders.push(Holder {
            secret,
            commitment: commitment_hex,
            index,
        });
    }
    if holders.is_empty() {
        return Err("no paid tickets".into());
    }

    let baseline = prove_and_consume(
        &terpd,
        &contract,
        &cfg,
        event_fp,
        domain_fp,
        sku_fp,
        &door,
        &tree,
        &holders[0],
        event_id,
    )?;
    let meter = pq_host::deploy(&terpd);
    let meter_addr = meter.as_ref().ok().map(String::as_str);
    let meter_err = meter.as_ref().err().map(String::as_str);
    let tachyon = track_a(
        &terpd,
        meter_addr,
        meter_err,
        event_fp,
        &tree,
        &holders,
        sku_fp,
        domain_fp,
    );
    let ligerito = track_b(&terpd, meter_addr, meter_err, event_id, domain, sku, &holders);
    let ok =
        baseline["status"] == "pass" && tachyon["status"] == "pass" && ligerito["status"] == "pass";
    let image = match (
        std::env::var("TERP_IMAGE_REPO").ok(),
        std::env::var("TERP_IMAGE_VERSION").ok(),
    ) {
        (Some(repo), Some(version)) => format!("{repo}:{version}"),
        _ => String::new(),
    };
    Ok(json!({
        "schema": "sezs-e2e-circuit/1",
        "ok": ok,
        "image": image,
        "eventId": event_id,
        "contract": contract,
        "chainId": manifest["chain"]["chainId"],
        "zkid": zkid,
        "leafCount": tree.len(),
        "root": root_hex,
        "tickets": paid_rows.iter().map(|p| json!({
            "commitment": p["commitment"],
            "txid": p["txid"],
            "detectedMs": p["detectedMs"],
        })).collect::<Vec<_>>(),
        "variants": {
            "baseline-halo2": baseline,
            "tachyon-pcd": tachyon,
            "ligerito-tree": ligerito,
        }
    }))
}

fn prove_and_consume(
    terpd: &Terpd,
    contract: &str,
    cfg: &Value,
    event_fp: pallas::Base,
    domain_fp: pallas::Base,
    sku_fp: pallas::Base,
    door: &[u8],
    tree: &GuestTree,
    holder: &Holder,
    event_id: &str,
) -> Result<Value, String> {
    let path = tree.path(holder.index)?;
    let mut rng = os_rng();
    let mut nonce = [0u8; 16];
    rand08::RngCore::fill_bytes(&mut rand08::rngs::OsRng, &mut nonce);
    let proven = bundle::prove(
        &ProveInput {
            secret: holder.secret,
            sku: sku_fp,
            event_id: event_fp,
            domain: domain_fp,
            path,
            alpha_nonce: nonce,
        },
        &mut rng,
    )?;
    let bundle = &proven.bundle;
    if hex::encode(bundle.root) != hex::encode(fp_to_le(&tree.root())) {
        return Err("proof root is not the guest-list root".into());
    }
    let message = consent::printed_message(event_fp, domain_fp, &bundle.nullifier, door)?;
    let sig = consent::sign(&proven.rsk, &message, &mut rng)?;
    // Confirm the same check the chain host runs, before spending gas on a bad bundle.
    bundle::verify(bundle, event_fp, domain_fp)?;
    if !consent::verify(&bundle.rk(), &message, &sig) {
        return Err("printed consent does not verify under rk".into());
    }

    let epoch = cfg["epoch"].as_u64().unwrap_or(0) as u32 + 1;
    let leaf_count = tree.len() as u32;
    if leaf_count < cfg["leaf_count"].as_u64().unwrap_or(0) as u32 {
        return Err("guest list shrank; refusing to publish a smaller root".into());
    }
    let root_bytes = fp_to_le(&tree.root());
    let admin = frost::Admin::dkg()?;
    let key_path = std::env::var("SEZS_E2E_FROST_KEYS")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(terpd.home.as_str()).join("guest-root-frost.bin"));
    admin.save(&key_path)?;
    let vk_hex = hex::encode(admin.verifying_key);
    let set_vk = terpd.execute(
        contract,
        "coord",
        &json!({"set_guest_root_vk": {"vk": vk_hex}}),
    )?;
    let frost_message = frost::guest_root_message(contract, epoch, leaf_count, &root_bytes);
    let frost_sig = admin.sign(&frost_message)?;
    let update = terpd.execute(
        contract,
        "coord",
        &json!({"update_guest_root": {
            "root": hex::encode(root_bytes),
            "leaf_count": leaf_count,
            "epoch": epoch,
            "frost_signature": hex::encode(frost_sig),
        }}),
    )?;
    let consume = terpd.execute(
        contract,
        "usher",
        &json!({"consume_ticket": {
            "proof": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bundle.proof),
            "root": hex::encode(bundle.root),
            "nullifier": hex::encode(bundle.nullifier),
            "event_id": hex::encode(fp_to_le(&event_fp)),
            "domain": hex::encode(fp_to_le(&domain_fp)),
            "rk_x": hex::encode(bundle.rk_x),
            "rk_y": hex::encode(bundle.rk_y),
            "consent": {"printed": {"sig": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, sig)}},
        }}),
    )?;
    let spent = terpd.smart(
        contract,
        &json!({"nullifier_spent": {"nullifier": hex::encode(bundle.nullifier)}}),
    )?;
    if spent["spent"] != json!(true) {
        return Err(format!(
            "nullifier not recorded spent after consume ({event_id})"
        ));
    }
    Ok(json!({
        "status": "pass",
        "verifier": "on-chain zk-wasmvm ConsumeTicket (printed RedPallas consent)",
        "proofBytes": bundle.proof.len(),
        "bundleBytes": bundle.to_bytes().len(),
        "nullifier": hex::encode(bundle.nullifier),
        "txs": {
            "setGuestRootVk": chain::tx_record(&set_vk),
            "updateGuestRoot": chain::tx_record(&update),
            "consumeTicket": chain::tx_record(&consume),
        }
    }))
}

fn track_a(
    terpd: &Terpd,
    meter: Option<&str>,
    meter_err: Option<&str>,
    event: pallas::Base,
    tree: &GuestTree,
    holders: &[Holder],
    sku: pallas::Base,
    domain: pallas::Base,
) -> Value {
    let built = (|| -> Result<Value, String> {
        let mut witnesses = Vec::with_capacity(holders.len());
        let mut nullifiers = Vec::with_capacity(holders.len());
        let root_bytes = fp_to_le(&tree.root());
        let event_bytes = fp_to_le(&event);
        let domain_bytes = fp_to_le(&domain);
        let mut signed = 0usize;
        for h in holders {
            let path = tree.path(h.index)?;
            let secret_bytes = fp_to_le(&h.secret);
            let key = TicketKey::from_ticket_secret(&secret_bytes);
            let n = nullifier(h.secret, event);
            let n_bytes = fp_to_le(&n);
            let msg = sezs_circuit_consent_bonsai::message(
                &key.public_key(),
                &n_bytes,
                &event_bytes,
                &domain_bytes,
                &root_bytes,
            );
            let sig = key.sign(&msg);
            if !sezs_circuit_consent_bonsai::verify(&key.public_key(), &msg, &sig) {
                return Err("Bonsai consent did not verify".into());
            }
            signed += 1;
            witnesses.push(TicketWitness {
                secret: fp_from_pallas(&h.secret),
                sku: fp_from_pallas(&sku),
                event: fp_from_pallas(&event),
                domain: fp_from_pallas(&domain),
                siblings: core::array::from_fn(|i| fp_from_pallas(&path.siblings[i])),
                bits: path.bits,
                bonsai_pk: key.public_key(),
            });
            nullifiers.push(n);
        }
        let acc = accumulate_guests(event, tree.root(), witnesses, nullifiers)?;
        if !acc.verified || !acc.header_ok {
            return Err(format!(
                "epoch verify={} header={}",
                acc.verified, acc.header_ok
            ));
        }
        let on_chain = match (meter, meter_err) {
            (Some(addr), _) => {
                let guest = match pq_host::ragu(terpd, addr, &acc.guest_envelope) {
                    Ok(tx) => json!({
                        "status": "pass",
                        "tag": 1,
                        "verifier": "ragu_verify",
                        "proofBytes": acc.guest_envelope.len().saturating_sub(138),
                        "envelopeBytes": acc.guest_envelope.len(),
                        "nativeVerifyMs": acc.guest_verify_ms,
                        "tx": chain::tx_record(&tx),
                    }),
                    Err(e) => json!({
                        "status": "fail",
                        "tag": 1,
                        "reason": e,
                        "proofBytes": acc.guest_envelope.len().saturating_sub(138),
                        "envelopeBytes": acc.guest_envelope.len(),
                        "nativeVerifyMs": acc.guest_verify_ms,
                    }),
                };
                let epoch = match pq_host::ragu(terpd, addr, &acc.epoch_envelope) {
                    Ok(tx) => json!({
                        "status": "pass",
                        "tag": 2,
                        "verifier": "ragu_verify",
                        "proofBytes": acc.compressed_bytes,
                        "envelopeBytes": acc.epoch_envelope.len(),
                        "nativeVerifyMs": acc.epoch_verify_ms,
                        "tx": chain::tx_record(&tx),
                    }),
                    Err(e) => json!({
                        "status": "fail",
                        "tag": 2,
                        "reason": e,
                        "proofBytes": acc.compressed_bytes,
                        "envelopeBytes": acc.epoch_envelope.len(),
                        "nativeVerifyMs": acc.epoch_verify_ms,
                    }),
                };
                let reason = [guest.get("reason"), epoch.get("reason")]
                    .into_iter()
                    .filter_map(|r| r.and_then(|v| v.as_str()))
                    .collect::<Vec<_>>()
                    .join("; ");
                json!({
                    "status": if guest["status"] == "pass" && epoch["status"] == "pass" { "pass" } else { "fail" },
                    "reason": reason,
                    "guest": guest,
                    "epoch": epoch,
                })
            }
            (_, Some(err)) => json!({"status": "fail", "reason": err}),
            _ => json!({"status": "fail", "reason": "meter contract was not deployed"}),
        };
        Ok(json!({
            "status": if on_chain["status"] == "pass" { "pass" } else { "fail" },
            "verifier": "ragu_verify host on the compressed guest and the sealed epoch; guest Bonsai consent verified natively",
            "guests": acc.guests,
            "compressedProofBytes": acc.compressed_bytes,
            "consent": consent_record(signed),
            "onChain": on_chain,
        }))
    })();
    built.unwrap_or_else(|e| json!({"status": "fail", "error": e}))
}

fn track_b(
    terpd: &Terpd,
    meter: Option<&str>,
    meter_err: Option<&str>,
    event_id: &str,
    domain: &str,
    sku: &str,
    holders: &[Holder],
) -> Value {
    let built = (|| -> Result<Value, String> {
        let event = event_word(event_id);
        let domain_w = word_of("sezs-domain-v3", domain);
        let sku_w = sku_word(sku);
        let mut tree = Blake3Tree::<B3_DEPTH>::new();
        let mut openings = Vec::new();
        let mut proved_key = None;
        for (i, h) in holders.iter().enumerate() {
            let secret_bytes = fp_to_le(&h.secret);
            let secret = digest_of(&secret_bytes);
            let index = tree.append(b3_commitment(&secret, &sku_w, &event));
            let pk = if i == 0 {
                let key = TicketKey::from_ticket_secret(&secret_bytes);
                let pk = key.public_key();
                proved_key = Some(key);
                pk
            } else {
                [0u8; 40]
            };
            openings.push((secret, index, pk));
        }
        let (secret, index, bonsai_pk) = openings[0];
        let (siblings, idx) = tree.path(index);
        let mut nonce_bytes = [0u8; 16];
        rand08::RngCore::fill_bytes(&mut rand08::rngs::OsRng, &mut nonce_bytes);
        let nonce = core::array::from_fn(|i| {
            u32::from_le_bytes(nonce_bytes[4 * i..4 * i + 4].try_into().unwrap())
        });
        let opening = Opening {
            secret,
            sku: sku_w,
            index: idx,
            siblings,
            bonsai_pk,
        };
        let expected = derive(&opening, &event, &domain_w, &nonce);
        if expected.root != tree.root() {
            return Err("BLAKE3 opening does not reach the tree root".into());
        }
        let built = build(&opening, &event, &domain_w, &nonce);
        let proof = prove(&built);
        let shape = verifier_shape::<B3_DEPTH>();
        if shape.circuit.shape.circuit.digest() != built.circuit.shape.circuit.digest() {
            return Err("verifier shape digest does not match the prover circuit".into());
        }
        let started = std::time::Instant::now();
        let st = verify::<B3_DEPTH>(&shape, &proof, &tree.root(), &event, &domain_w, &nonce)
            .map_err(|e| format!("ligerito verify {e:?}"))?;
        let native_verify_ms = started.elapsed().as_secs_f64() * 1000.0;
        let submitted = on_chain_ticket(&shape, &proof)?;
        if st.consent_key != b3_consent(&st.nullifier, &bonsai_pk) {
            return Err("consent binding does not match the Bonsai public key".into());
        }
        let key = proved_key.ok_or("missing Bonsai key")?;
        let msg = sezs_circuit_consent_bonsai::message(
            &bonsai_pk,
            &digest_bytes(&st.nullifier),
            &word_bytes(&event),
            &word_bytes(&domain_w),
            &digest_bytes(&tree.root()),
        );
        let sig = key.sign(&msg);
        if !sezs_circuit_consent_bonsai::verify(&key.public_key(), &msg, &sig) {
            return Err("Bonsai consent did not verify".into());
        }
        let on_chain = match (meter, meter_err) {
            (Some(addr), _) => match pq_host::ligerito(
                terpd,
                addr,
                &submitted.params,
                &submitted.vk_body,
                &submitted.proof,
                &submitted.instances,
            ) {
                Ok((zkid, tx)) => json!({
                    "status": "pass",
                    "verifier": "proof_instance_verify Flock host",
                    "zkid": zkid,
                    "proofBytes": submitted.proof.len(),
                    "instanceBytes": submitted.instances.len(),
                    "nativeVerifyMs": native_verify_ms,
                    "tx": chain::tx_record(&tx),
                }),
                Err(e) => json!({
                    "status": "fail",
                    "reason": e,
                    "proofBytes": submitted.proof.len(),
                    "instanceBytes": submitted.instances.len(),
                    "paramsBytes": submitted.params.len(),
                    "vkBodyBytes": submitted.vk_body.len(),
                    "nativeVerifyMs": native_verify_ms,
                }),
            },
            (_, Some(err)) => json!({"status": "fail", "reason": err}),
            _ => json!({"status": "fail", "reason": "meter contract was not deployed"}),
        };
        Ok(json!({
            "status": if on_chain["status"] == "pass" { "pass" } else { "fail" },
            "verifier": "Ligerito host via proof_instance_verify; guest Bonsai consent verified natively",
            "guests": holders.len(),
            "proofBytes": submitted.proof.len(),
            "ticketBytes": proof.to_bytes().len(),
            "depth": B3_DEPTH,
            "consent": consent_record(1),
            "onChain": on_chain,
        }))
    })();
    built.unwrap_or_else(|e| json!({"status": "fail", "error": e}))
}

fn consent_record(signed: usize) -> Value {
    json!({
        "scheme": "bonsai-zpq-sha2-160",
        "rev": "995e708",
        "mode": "regular",
        "stateless": true,
        "nativeVerify": "pass",
        "signatures": signed,
        "onChain": {
            "status": "blocked",
            "reason": "bonsai_verify host function is owned by sezs-bonsai-cosmwasm; this circuit binds the public key and the message only",
        },
    })
}

fn digest_of(bytes: &[u8; 32]) -> sezs_circuit_ligerito_tree::Digest {
    core::array::from_fn(|i| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap()))
}

fn expect_hex(what: &str, got: &Value, expect: &[u8; 32]) -> Result<(), String> {
    let raw = decode_hex_field(got)?;
    if raw.as_slice() != expect {
        return Err(format!(
            "{what} on chain does not match the circuit encoding"
        ));
    }
    Ok(())
}

fn decode_hex_field(v: &Value) -> Result<Vec<u8>, String> {
    let s = v.as_str().ok_or("expected a hex string")?;
    decode_hex_str(s)
}

fn decode_hex32(s: &str) -> Result<[u8; 32], String> {
    let v = decode_hex_str(s)?;
    v.as_slice()
        .try_into()
        .map_err(|_| format!("expected 32 bytes, got {}", v.len()))
}

fn decode_hex_str(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim().trim_start_matches("0x");
    hex::decode(s).map_err(|e| e.to_string())
}

fn string_list(v: &Value) -> Result<Vec<String>, String> {
    v.as_array()
        .ok_or("expected a string array")?
        .iter()
        .map(|x| {
            x.as_str()
                .map(|s| s.trim_start_matches("0x").to_ascii_lowercase())
                .ok_or("leaf is not a string".to_string())
        })
        .collect()
}

fn read_json(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_public(path: &Path, v: &Value) -> Result<(), String> {
    fs::write(
        path,
        serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

fn write_private(path: &Path, v: &Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(())
}
