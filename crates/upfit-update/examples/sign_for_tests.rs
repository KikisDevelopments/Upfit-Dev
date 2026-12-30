//! Signs any file with a key of a scripted test, also wrongly on purpose: `sign_for_tests <file> <64 hex digits>` prints the
//! signature, `sign_for_tests public <64 hex digits>` the public half. Checks nothing. A real key never goes here: this
//! takes it as an argument.

use ed25519_dalek::{Signer, SigningKey};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [what, key] = args.as_slice() else { panic!("sign_for_tests <file> <key>, or public <key>") };
    let key: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&key[2 * i..2 * i + 2], 16).expect("hex digits")).collect();
    let key = SigningKey::from_bytes(&key.try_into().expect("32 bytes"));
    let out = if what == "public" { key.verifying_key().to_bytes().to_vec() } else { key.sign(&std::fs::read(what).expect("the file")).to_bytes().to_vec() };
    println!("{}", out.iter().map(|b| format!("{b:02x}")).collect::<String>());
}
