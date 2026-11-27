//! CI helper: sign a release zip.  usage: sign-release <zip> <version>   (key in WATCHWELL_SIGNING_KEY, base64 32-byte seed)
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (zip, version) = (&args[1], args[2].trim_start_matches('v'));
    let key = std::env::var("WATCHWELL_SIGNING_KEY").expect("WATCHWELL_SIGNING_KEY not set");
    let seed: [u8; 32] = base64::engine::general_purpose::STANDARD
        .decode(key.trim())
        .expect("key is not base64")
        .try_into()
        .expect("key must be 32 bytes");
    let sk = SigningKey::from_bytes(&seed);
    let bytes = std::fs::read(zip).expect("read zip");
    let hash = hex(&Sha256::digest(&bytes));
    let msg = format!("watchwell {version} {hash}");
    let sig = sk.sign(msg.as_bytes());
    let out = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());
    std::fs::write(format!("{zip}.sig"), &out).expect("write sig");
    println!("signed: {msg}");
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
