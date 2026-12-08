//! ZPQ-SHA2-160 is research code. Do not protect anything of value with it.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use bonsai_e2e::{frame_checkin, Signer, DEFAULT_HARD_STOP};

fn main() -> ExitCode {
    match dispatch() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("bonsai-e2e: {err}");
            ExitCode::from(1)
        }
    }
}

fn dispatch() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let cmd = args.next().ok_or("usage: bonsai-e2e run|bpq|keygen|sign|verify")?;
    match cmd.as_str() {
        "run" => {
            let manifest = need(&mut args, "--manifest")?;
            let artifacts = need(&mut args, "--artifacts")?;
            let terpd = need(&mut args, "--terpd")?;
            bonsai_e2e::run(PathBuf::from(manifest).as_path(), PathBuf::from(artifacts).as_path(), &terpd)
        }
        "bpq" => {
            let manifest = need(&mut args, "--manifest")?;
            let artifacts = need(&mut args, "--artifacts")?;
            let terpd = need(&mut args, "--terpd")?;
            let ed448 = need(&mut args, "--ed448-wasm")?;
            bonsai_e2e::run_bpq(
                PathBuf::from(manifest).as_path(),
                PathBuf::from(artifacts).as_path(),
                &terpd,
                PathBuf::from(ed448).as_path(),
            )
        }
        "keygen" => {
            let dir = PathBuf::from(need(&mut args, "--dir")?);
            let ceiling = match args.next() {
                Some(flag) if flag == "--ceiling" => {
                    let raw = args.next().ok_or("--ceiling needs a number")?;
                    raw.parse::<u64>().map_err(|e| e.to_string())?
                }
                Some(other) => return Err(format!("unknown arg {other}")),
                None => DEFAULT_HARD_STOP,
            };
            let signer = Signer::keygen(&dir, ceiling).map_err(|e| e.to_string())?;
            eprintln!("research scheme: do not protect anything of value with it");
            println!("{}", hex::encode(signer.public_key()));
            Ok(())
        }
        "sign" => {
            let dir = PathBuf::from(need(&mut args, "--dir")?);
            let message = fs::read(need(&mut args, "--message-file")?).map_err(|e| e.to_string())?;
            let framed = frame_checkin(&message)?;
            let out = PathBuf::from(need(&mut args, "--out")?);
            let mut signer = Signer::open(&dir).map_err(|e| e.to_string())?;
            let signature = signer.sign(&framed).map_err(|e| e.to_string())?;
            fs::write(&out, signature).map_err(|e| e.to_string())?;
            eprintln!("research scheme: do not protect anything of value with it");
            Ok(())
        }
        "verify" => {
            let pk = hex::decode(need(&mut args, "--public-key")?).map_err(|e| e.to_string())?;
            let message = fs::read(need(&mut args, "--message-file")?).map_err(|e| e.to_string())?;
            let framed = frame_checkin(&message)?;
            let signature = fs::read(need(&mut args, "--signature-file")?).map_err(|e| e.to_string())?;
            if zpq_sha2_160::verify(&pk, &framed, &signature) {
                println!("ok");
                Ok(())
            } else {
                Err("reject".into())
            }
        }
        other => Err(format!("unknown command {other}")),
    }
}

fn need(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    let got = args.next().ok_or_else(|| format!("missing {flag}"))?;
    if got != flag {
        return Err(format!("expected {flag}, got {got}"));
    }
    args.next().ok_or_else(|| format!("{flag} needs a value"))
}
