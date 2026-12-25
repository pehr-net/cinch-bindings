//! Calls the Cinch library from Rust: `hexlify` takes a byte slice and returns a `Vec<u8>`.
fn main() {
    let hex: Vec<u8> = hexlify::hexlify(b"cinch");
    assert_eq!(hex, b"63696e6368");
    let every: Vec<u8> = (0..=255).collect();
    let want: String = every.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hexlify::hexlify(&every), want.as_bytes());
    assert!(hexlify::leak_check());
    println!("rust: hexlify(b\"cinch\") is {}", String::from_utf8_lossy(&hex));
}
