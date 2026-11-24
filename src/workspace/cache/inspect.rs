//! Internal cache inspection and tampering helpers for integration tests.

use super::{
    CHECKED_INDEX_SCHEMA, CHECKED_UNIT_SCHEMA, Checked, CheckedIndex, LEGACY_CHECKED_SCHEMA,
    SEMANTIC_MANIFEST_SCHEMA, SEMANTIC_UNIT_SCHEMA, SOURCE_MANIFEST_SCHEMA, SemanticManifest,
    SourceManifest, SourceManifestPayload, decode_envelope, encode_envelope, load_unit_shard,
    publish_cached, store_unit_shard,
};
use crate::{check, codec, fingerprint};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub enum SemanticDamage {
    UnknownSchema,
    TruncatedManifest,
    TruncatedUnitShard,
    MissingUnit,
    WrongSymbol,
    WrongSafety,
    UnknownEdge,
    WrongPermissionFact,
    ClearFirstDependencies,
}

#[must_use]
pub fn semantic_state_path(cache: &Path) -> PathBuf {
    std::fs::read_dir(cache.join("semantic-state"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "bin"))
        .unwrap()
}

pub fn corrupt_first_checked_unit_shard(cache: &Path) {
    let checked_path = std::fs::read_dir(cache.join("checked"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "bin"))
        .unwrap();
    let bytes = std::fs::read(&checked_path).unwrap();
    let (schema, digest, payload) = decode_envelope(&bytes).unwrap();
    assert_eq!(schema, CHECKED_INDEX_SCHEMA);
    assert_eq!(fingerprint::bytes(payload), digest);
    let index: CheckedIndex = codec::from_slice(payload).unwrap();
    let shard = cache
        .join("checked-units")
        .join(format!("{}.bin", index.units[0]));
    let mut shard_bytes = std::fs::read(&shard).unwrap();
    shard_bytes.truncate(shard_bytes.len() / 2);
    publish_cached(&shard, &shard_bytes).unwrap();
}

pub fn rewrite_checked_as_legacy_json(cache: &Path) {
    let checked_path = std::fs::read_dir(cache.join("checked"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "bin"))
        .unwrap();
    let bytes = std::fs::read(&checked_path).unwrap();
    let (schema, digest, payload) = decode_envelope(&bytes).unwrap();
    assert_eq!(schema, CHECKED_INDEX_SCHEMA);
    assert_eq!(fingerprint::bytes(payload), digest);
    let index: CheckedIndex = codec::from_slice(payload).unwrap();
    let units_dir = cache.join("checked-units");
    let functions: Vec<_> = index
        .units
        .iter()
        .map(|shard| {
            load_unit_shard::<check::Function>(&units_dir, CHECKED_UNIT_SCHEMA, shard).unwrap()
        })
        .collect();
    let program = check::Program {
        statics: index.statics,
        types: index.types,
        functions,
        main: index.main,
        test_cases: index.test_cases,
        dispatch_bindings: HashMap::new(),
    };
    let program_json = serde_json::to_string(&program).unwrap();
    let legacy_digest = fingerprint::bytes(program_json.as_bytes());
    let wrapped = serde_json::to_vec(&Checked {
        schema: LEGACY_CHECKED_SCHEMA.into(),
        digest: legacy_digest.clone(),
        program: program_json,
    })
    .unwrap();
    let key = checked_path
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    publish_cached(&cache.join("checked").join(format!("{key}.json")), &wrapped).unwrap();
    std::fs::remove_file(&checked_path).unwrap();

    for entry in std::fs::read_dir(cache.join("source-manifests")).unwrap() {
        let manifest_path = entry.unwrap().path();
        let raw = std::fs::read(&manifest_path).unwrap();
        let saved: SourceManifest = serde_json::from_slice(&raw).unwrap();
        let mut payload: SourceManifestPayload = serde_json::from_str(&saved.payload).unwrap();
        if payload.checked_key == key {
            payload.checked_digest.clone_from(&legacy_digest);
            let serialized = serde_json::to_string(&payload).unwrap();
            let outer = serde_json::to_vec(&SourceManifest {
                schema: SOURCE_MANIFEST_SCHEMA.into(),
                digest: fingerprint::bytes(serialized.as_bytes()),
                payload: serialized,
            })
            .unwrap();
            publish_cached(&manifest_path, &outer).unwrap();
        }
    }
}

pub fn damage_semantic_state(cache: &Path, damage: SemanticDamage) {
    let manifest_path = semantic_state_path(cache);
    let raw = std::fs::read(&manifest_path).unwrap();
    let (schema, digest, payload) = decode_envelope(&raw).unwrap();
    assert_eq!(schema, SEMANTIC_MANIFEST_SCHEMA);
    assert_eq!(fingerprint::bytes(payload), digest);
    let mut manifest: SemanticManifest = codec::from_slice(payload).unwrap();
    let units_dir = cache.join("semantic-units");
    let mut functions: Vec<check::Function> = manifest
        .shards
        .iter()
        .map(|shard| load_unit_shard(&units_dir, SEMANTIC_UNIT_SCHEMA, shard).unwrap())
        .collect();

    let mut rewrite_schema = SEMANTIC_MANIFEST_SCHEMA;
    match damage {
        SemanticDamage::UnknownSchema => {
            rewrite_schema = "unknown-semantic-schema";
        }
        SemanticDamage::TruncatedManifest => {
            let mut truncated = raw;
            truncated.truncate(truncated.len() / 2);
            publish_cached(&manifest_path, &truncated).unwrap();
            return;
        }
        SemanticDamage::TruncatedUnitShard => {
            let shard = units_dir.join(format!("{}.bin", manifest.shards[0]));
            let mut truncated = std::fs::read(&shard).unwrap();
            truncated.truncate(truncated.len() / 2);
            publish_cached(&shard, &truncated).unwrap();
            return;
        }
        SemanticDamage::MissingUnit => {
            manifest.units.pop();
            manifest.edge_digest = check::edge_list_digest(&manifest.units);
        }
        SemanticDamage::WrongSymbol => {
            functions[0].symbol = "stale-symbol".into();
            manifest.shards[0] =
                store_unit_shard(&units_dir, SEMANTIC_UNIT_SCHEMA, &functions[0]).unwrap();
        }
        SemanticDamage::WrongSafety => {
            manifest.units[0].safety_fingerprint = "stale-safety".into();
        }
        SemanticDamage::UnknownEdge => {
            manifest.units[1].dependencies[0].target = "missing-target".into();
            manifest.edge_digest = check::edge_list_digest(&manifest.units);
        }
        SemanticDamage::WrongPermissionFact => {
            functions[0].portable = !functions[0].portable;
            manifest.shards[0] =
                store_unit_shard(&units_dir, SEMANTIC_UNIT_SCHEMA, &functions[0]).unwrap();
        }
        SemanticDamage::ClearFirstDependencies => {
            let dependent = manifest
                .units
                .iter_mut()
                .find(|unit| !unit.dependencies.is_empty())
                .unwrap();
            dependent.dependencies.clear();
            manifest.edge_digest = check::edge_list_digest(&manifest.units);
        }
    }

    let encoded = codec::to_vec(&manifest).unwrap();
    publish_cached(&manifest_path, &encode_envelope(rewrite_schema, &encoded)).unwrap();
}
