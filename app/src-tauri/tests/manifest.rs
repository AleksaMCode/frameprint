//! The frontend's `package.json` names the same version, author and licence
//! as the workspace `Cargo.toml`, which is where they are set. npm requires
//! its own copy; this catches a release that bumps one and not the other.

#![expect(
    clippy::unwrap_used,
    reason = "a missing or broken package.json must fail the test"
)]

use std::path::Path;

fn package_json() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../package.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn package_json_matches_cargo_toml() {
    let package = package_json();
    let field = |name: &str| package[name].as_str().unwrap_or_default().to_owned();
    assert_eq!(
        field("version"),
        env!("CARGO_PKG_VERSION"),
        "set the version in app/package.json to the one in Cargo.toml"
    );
    assert_eq!(
        field("author"),
        env!("CARGO_PKG_AUTHORS"),
        "set the author in app/package.json to the one in Cargo.toml"
    );
    assert_eq!(
        field("license"),
        env!("CARGO_PKG_LICENSE"),
        "set the licence in app/package.json to the one in Cargo.toml"
    );
}
