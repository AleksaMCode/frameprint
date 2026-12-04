//! The workspace's crates take `frameprint-core` from the workspace, which
//! names it by path alone. A crate naming a version of its own would stop
//! `cargo update` once the workspace's version moved past it, and a release
//! would have to remember to change it too.

#![expect(
    clippy::unwrap_used,
    reason = "a missing or broken manifest must fail the test"
)]

use std::path::{Path, PathBuf};

use toml::{Table, Value};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn manifest(dir: &Path) -> Table {
    toml::from_str(&std::fs::read_to_string(dir.join("Cargo.toml")).unwrap()).unwrap()
}

/// Every `frameprint-core` entry in `manifest`'s dependency tables, with the
/// table it is in.
fn core_entries(manifest: &Table) -> Vec<(&'static str, &Value)> {
    ["dependencies", "dev-dependencies", "build-dependencies"]
        .into_iter()
        .filter_map(|table| {
            let entry = manifest.get(table)?.as_table()?.get("frameprint-core")?;
            Some((table, entry))
        })
        .collect()
}

#[test]
fn every_crate_takes_frameprint_core_from_the_workspace() {
    let root = root();
    let workspace = manifest(&root);
    let workspace_core = &workspace["workspace"]["dependencies"]["frameprint-core"];
    assert!(
        workspace_core.get("path").is_some() && workspace_core.get("version").is_none(),
        "the workspace names frameprint-core by path alone: {workspace_core}"
    );
    let members = workspace["workspace"]["members"].as_array().unwrap();
    let mut found = 0_usize;
    for member in members {
        let member = member.as_str().unwrap();
        for (table, entry) in core_entries(&manifest(&root.join(member))) {
            found += 1_usize;
            assert_eq!(
                entry.as_table().map(Table::len),
                Some(1),
                "{member}'s {table}: frameprint-core = {entry}; use `frameprint-core.workspace = true`"
            );
            assert_eq!(
                entry.get("workspace").and_then(Value::as_bool),
                Some(true),
                "{member}'s {table}: frameprint-core = {entry}; use `frameprint-core.workspace = true`"
            );
        }
    }
    // The CLI, the app and xtask all use it.
    assert_eq!(found, 3_usize, "frameprint-core entries in {members:?}");
}
