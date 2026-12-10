//! CLI helper for Hark FIPS 204 ML-DSA-87 release signing and verification.
//!
//! Usage:
//! - `hark-pq-sign keygen --priv <path> --pub <path>`
//! - `hark-pq-sign sign --key-env <VAR> --asset <path> [--name <asset-name>] --out <sig-path>`
//! - `hark-pq-sign verify --pub <path> --asset <path> [--name <asset-name>] --sig <sig-path>`

use hark_crypto::mldsa::{
    generate_keypair, parse_trusted_pubkeys, sign_file, verify_file, DetachedSignature,
};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("hark-pq-sign: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err("expected subcommand: keygen | sign | verify".into());
    };
    let rest = &args[1..];
    match cmd {
        "keygen" => cmd_keygen(rest),
        "sign" => cmd_sign(rest),
        "verify" => cmd_verify(rest),
        other => Err(format!(
            "unknown subcommand {other:?} (expected keygen, sign, or verify)"
        )),
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn req_flag(args: &[String], name: &str) -> Result<String, String> {
    flag(args, name).ok_or_else(|| format!("missing required flag {name}"))
}

fn cmd_keygen(args: &[String]) -> Result<(), String> {
    let priv_path = PathBuf::from(req_flag(args, "--priv")?);
    let pub_path = PathBuf::from(req_flag(args, "--pub")?);
    if priv_path.exists() {
        return Err(format!(
            "refusing to overwrite existing private key at {}",
            priv_path.display()
        ));
    }
    let kp = generate_keypair().map_err(|e| e.to_string())?;
    write_private_file(&priv_path, kp.private_pkcs8_b64.as_bytes())?;
    let pub_body = format!(
        "# Hark ML-DSA-87 release signing public key (fingerprint: {})\n{}\n",
        kp.fingerprint, kp.public_key_b64
    );
    std::fs::write(&pub_path, pub_body)
        .map_err(|e| format!("cannot write {}: {e}", pub_path.display()))?;
    println!(
        "generated ML-DSA-87 keypair (fingerprint: {})",
        kp.fingerprint
    );
    Ok(())
}

fn write_private_file(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    f.write_all(b"\n")
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(())
}

fn cmd_sign(args: &[String]) -> Result<(), String> {
    let key_env = req_flag(args, "--key-env")?;
    let asset = PathBuf::from(req_flag(args, "--asset")?);
    let out = PathBuf::from(req_flag(args, "--out")?);
    let asset_name = match flag(args, "--name") {
        Some(n) => n,
        None => asset
            .file_name()
            .ok_or("asset path has no filename")?
            .to_string_lossy()
            .into_owned(),
    };
    let priv_b64 = std::env::var(&key_env)
        .map_err(|_| format!("environment variable {key_env} is not set"))?;
    let sig = sign_file(&asset, &asset_name, &priv_b64).map_err(|e| e.to_string())?;
    std::fs::write(&out, sig.to_text())
        .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    println!(
        "signed {} -> {} (key {})",
        asset_name,
        out.display(),
        sig.key_fingerprint
    );
    Ok(())
}

fn cmd_verify(args: &[String]) -> Result<(), String> {
    let pub_path = PathBuf::from(req_flag(args, "--pub")?);
    let asset = PathBuf::from(req_flag(args, "--asset")?);
    let sig_path = PathBuf::from(req_flag(args, "--sig")?);
    let asset_name = match flag(args, "--name") {
        Some(n) => n,
        None => asset
            .file_name()
            .ok_or("asset path has no filename")?
            .to_string_lossy()
            .into_owned(),
    };
    let pub_text = std::fs::read_to_string(&pub_path)
        .map_err(|e| format!("cannot read {}: {e}", pub_path.display()))?;
    let pubkeys = parse_trusted_pubkeys(&pub_text).map_err(|e| e.to_string())?;
    let sig_text = std::fs::read_to_string(&sig_path)
        .map_err(|e| format!("cannot read {}: {e}", sig_path.display()))?;
    let sig = DetachedSignature::parse(&sig_text).map_err(|e| e.to_string())?;
    let fp = verify_file(&asset, &asset_name, &sig, &pubkeys).map_err(|e| e.to_string())?;
    println!("verified {asset_name} with ML-DSA-87 key {fp}");
    Ok(())
}
