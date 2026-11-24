//! Canonical construction of build and generated-name identities.
//!
//! Each identity kind owns its schema and encoding here. The cache still owns
//! reuse policy and publication; this module only names and hashes inputs.

use crate::config::{ArtifactKind, CompileProfile, Profile};
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsStr;

const CHECKED_SEMANTIC_SCHEMA: &str = "zeo-checked-semantic-v1";
const SOURCE_REQUEST_SCHEMA: &str = "zeo-source-request-v2";
const NATIVE_OBJECT_BASE_SCHEMA: &str = "zeo-native-object-base-v3";
const NATIVE_OBJECT_SCHEMA: &str = "zeo-native-object-v4";
// v9 includes float_mode in NativeLinkIdentity alongside linker and incremental_link.
const NATIVE_LINK_SCHEMA: &str = "zeo-native-link-v9";
const PACKAGE_INTEGRITY_SCHEMA: &str = "zeo-package-integrity-v1";
const PACKAGE_LOGICAL_SCHEMA: &str = "zeo-package-logical-v1";
const GENERATED_SYMBOL_SCHEMA: &str = "zeo-generated-symbol-v1";
const DISPATCH_TABLE_SYMBOL_SCHEMA: &str = "zeo-dispatch-table-symbol-v1";
const RELEASE_ADAPTER_SYMBOL_SCHEMA: &str = "zeo-release-adapter-symbol-v1";
const GENERIC_MODULE_ALIAS_SCHEMA: &str = "zeo-generic-module-alias-v1";
const GENERIC_SPECIALIZATION_SCHEMA: &str = "zeo-generic-specialization-v1";
const INTERFACE_IMPLEMENTATION_SCHEMA: &str = "zeo-interface-implementation-v1";
const INHERENT_IMPLEMENTATION_SCHEMA: &str = "zeo-inherent-implementation-v1";
const OPAQUE_TYPE_SCHEMA: &str = "zeo-opaque-type-v1";

#[derive(Serialize)]
struct Encoding<'a, T> {
    schema: &'static str,
    value: &'a T,
}

fn canonical<T: Serialize>(schema: &'static str, value: &T) -> Vec<u8> {
    serde_json::to_vec(&Encoding { schema, value })
        .expect("identity values have infallible JSON encodings")
}

fn digest<T: Serialize>(schema: &'static str, value: &T) -> String {
    crate::fingerprint::bytes(&canonical(schema, value))
}

#[derive(Serialize)]
struct CheckedSource<'a> {
    logical_name: &'a str,
    module: &'a str,
    imports: &'a BTreeMap<String, String>,
    contents: &'a str,
}

#[derive(Serialize)]
struct CheckedSemantic<'a> {
    compiler: &'a str,
    entry_module: &'a str,
    test_entry: Option<&'a str>,
    test_harness: &'a [String],
    artifact_kind: ArtifactKind,
    sources: Vec<CheckedSource<'a>>,
    settings: &'a crate::comptime::config::Settings,
}

pub(crate) fn checked_semantic(compiler: &str, project: &crate::project::Project) -> String {
    let sources = project
        .sources
        .iter()
        .map(|source| CheckedSource {
            logical_name: &source.logical,
            module: &source.module,
            imports: &source.imports,
            contents: &source.text,
        })
        .collect();
    digest(
        CHECKED_SEMANTIC_SCHEMA,
        &CheckedSemantic {
            compiler,
            entry_module: &project.entry,
            test_entry: project.test_entry.as_deref(),
            test_harness: &project.test_harness,
            artifact_kind: project.kind,
            sources,
            settings: &project.settings,
        },
    )
}

#[derive(Serialize)]
struct SourceRequest<'a> {
    compiler: &'a str,
    input: &'a [u8],
    settings: &'a crate::comptime::config::Settings,
    artifact_kind: ArtifactKind,
    test_entry: Option<&'a str>,
    test_harness: &'a [String],
}

pub(crate) fn source_request(
    compiler: &str,
    input: &[u8],
    settings: &crate::comptime::config::Settings,
    artifact_kind: ArtifactKind,
    test_entry: Option<&str>,
    test_harness: &[String],
) -> String {
    digest(
        SOURCE_REQUEST_SCHEMA,
        &SourceRequest {
            compiler,
            input,
            settings,
            artifact_kind,
            test_entry,
            test_harness,
        },
    )
}

#[derive(Serialize)]
struct NativeObjectBase<'a> {
    toolchain: Option<&'a str>,
    generated_c_digest: &'a str,
    profile: CompileProfile<'a>,
    artifact_kind: ArtifactKind,
    debug_location: &'a str,
    c_language_profile: &'static str,
}

pub(crate) struct NativeObjectIdentity<'a> {
    value: NativeObjectBase<'a>,
}

impl<'a> NativeObjectIdentity<'a> {
    pub(crate) fn new(
        toolchain: Option<&'a str>,
        generated_c_digest: &'a str,
        profile: &'a Profile,
        artifact_kind: ArtifactKind,
        debug_location: &'a str,
    ) -> Self {
        Self {
            value: NativeObjectBase {
                toolchain,
                generated_c_digest,
                profile: profile.compile_key(),
                artifact_kind,
                debug_location,
                c_language_profile: "C11-profile-v1",
            },
        }
    }

    pub(crate) fn base_key(&self) -> String {
        digest(NATIVE_OBJECT_BASE_SCHEMA, &self.value)
    }

    pub(crate) fn key(&self, dependency_closure: Option<&str>) -> String {
        match dependency_closure {
            Some(dependency_closure) => digest(
                NATIVE_OBJECT_SCHEMA,
                &NativeObject {
                    base: self.base_key(),
                    dependency_closure,
                },
            ),
            None => self.base_key(),
        }
    }
}

#[derive(Serialize)]
struct NativeObject<'a> {
    base: String,
    dependency_closure: &'a str,
}

#[derive(Serialize)]
struct NativeLink<'a> {
    toolchain: Option<&'a str>,
    objects: &'a [(String, String)],
    profile: &'a Profile,
    artifact_kind: ArtifactKind,
    image_name: Option<&'a OsStr>,
    debug_location: &'a str,
}

pub(crate) struct NativeLinkIdentity<'a> {
    value: NativeLink<'a>,
}

impl<'a> NativeLinkIdentity<'a> {
    pub(crate) fn new(
        toolchain: Option<&'a str>,
        objects: &'a [(String, String)],
        profile: &'a Profile,
        artifact_kind: ArtifactKind,
        image_name: Option<&'a OsStr>,
        debug_location: &'a str,
    ) -> Self {
        Self {
            value: NativeLink {
                toolchain,
                objects,
                profile,
                artifact_kind,
                image_name,
                debug_location,
            },
        }
    }

    pub(crate) fn encoding(&self) -> Vec<u8> {
        canonical(NATIVE_LINK_SCHEMA, &self.value)
    }

    pub(crate) fn key(&self) -> String {
        crate::fingerprint::bytes(&self.encoding())
    }
}

pub(crate) fn package_integrity(contents: &BTreeMap<String, String>) -> String {
    format!("sha256:{}", digest(PACKAGE_INTEGRITY_SCHEMA, contents))
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum PackageSource<'a> {
    Editable { path: &'a str },
    Registry { registry: &'a str, version: &'a str },
}

#[derive(Serialize)]
struct PackageLogical<'a> {
    name: &'a str,
    source: PackageSource<'a>,
}

pub(crate) fn editable_package(name: &str, path: &str) -> String {
    let value = PackageLogical {
        name,
        source: PackageSource::Editable { path },
    };
    format!("{name}@editable:{}", digest(PACKAGE_LOGICAL_SCHEMA, &value))
}

pub(crate) fn published_package(name: &str, registry: &str, version: &str) -> String {
    let value = PackageLogical {
        name,
        source: PackageSource::Registry { registry, version },
    };
    format!(
        "{name}@{version}:{}",
        digest(PACKAGE_LOGICAL_SCHEMA, &value)
    )
}

#[derive(Serialize)]
struct GeneratedSymbol<'a> {
    semantic_identity: &'a str,
}

pub(crate) fn generated_symbol(identity: &str) -> String {
    format!(
        "zeo_{}",
        digest(
            GENERATED_SYMBOL_SCHEMA,
            &GeneratedSymbol {
                semantic_identity: identity,
            },
        )
    )
}

#[derive(Serialize)]
struct DispatchTableSymbol<'a> {
    view: crate::check::Type,
    methods: &'a [&'a str],
}

pub(crate) fn dispatch_table_symbol(view: crate::check::Type, methods: &[&str]) -> String {
    format!(
        "zeo_dispatch_{}",
        digest(
            DISPATCH_TABLE_SYMBOL_SCHEMA,
            &DispatchTableSymbol { view, methods },
        )
    )
}

pub(crate) fn release_adapter_symbol(function: &str) -> String {
    format!(
        "zeo_release_{}",
        digest(RELEASE_ADAPTER_SYMBOL_SCHEMA, &function)
    )
}

pub(crate) fn generic_module_alias(module: &str) -> String {
    format!("$module_{}", digest(GENERIC_MODULE_ALIAS_SCHEMA, &module))
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum GenericArgument {
    Type { representation: String },
    Value { ty: String, value: String },
}

pub(crate) struct GenericSpecializationIdentity {
    owner: String,
    function: String,
    arguments: Vec<GenericArgument>,
}

impl GenericSpecializationIdentity {
    pub(crate) fn new(owner: &str, function: &str) -> Self {
        Self {
            owner: owner.into(),
            function: function.into(),
            arguments: Vec::new(),
        }
    }

    pub(crate) fn push_type(&mut self, representation: &str) {
        self.arguments.push(GenericArgument::Type {
            representation: representation.into(),
        });
    }

    pub(crate) fn push_value(&mut self, ty: &str, value: &str) {
        self.arguments.push(GenericArgument::Value {
            ty: ty.into(),
            value: value.into(),
        });
    }

    pub(crate) fn key(&self) -> String {
        String::from_utf8(canonical(GENERIC_SPECIALIZATION_SCHEMA, self))
            .expect("canonical JSON is UTF-8")
    }

    pub(crate) fn symbol(&self) -> String {
        format!(
            "$specialize_{}",
            digest(GENERIC_SPECIALIZATION_SCHEMA, self)
        )
    }
}

impl Serialize for GenericSpecializationIdentity {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        (&self.owner, &self.function, &self.arguments).serialize(serializer)
    }
}

#[derive(Serialize)]
struct InterfaceImplementation<'a> {
    owner: &'a str,
    interface: &'a str,
    ty: crate::check::Type,
    method: &'a str,
}

pub(crate) fn interface_implementation_symbol(
    owner: &str,
    interface: &str,
    ty: crate::check::Type,
    method: &str,
) -> String {
    format!(
        "$impl_{}",
        digest(
            INTERFACE_IMPLEMENTATION_SCHEMA,
            &InterfaceImplementation {
                owner,
                interface,
                ty,
                method,
            },
        )
    )
}

#[derive(Serialize)]
struct InherentImplementation<'a> {
    owner: &'a str,
    ty: crate::check::Type,
    method: &'a str,
}

pub(crate) fn inherent_implementation_symbol(
    owner: &str,
    ty: crate::check::Type,
    method: &str,
) -> String {
    format!(
        "$inherent_{}",
        digest(
            INHERENT_IMPLEMENTATION_SCHEMA,
            &InherentImplementation { owner, ty, method },
        )
    )
}

pub(crate) fn opaque_type_symbol(identity: &str) -> String {
    format!("$opaque_{}", digest(OPAQUE_TYPE_SCHEMA, &identity))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> Profile {
        Profile::named("iteration").unwrap()
    }

    #[test]
    fn schema_changes_are_safe_misses() {
        assert_ne!(digest("schema-v1", &"same"), digest("schema-v2", &"same"));
    }

    #[test]
    fn checked_semantic_identity_tracks_compiler_identity() {
        let settings = crate::comptime::config::Settings::default();
        let imports = BTreeMap::new();
        let make = |compiler| CheckedSemantic {
            compiler,
            entry_module: "main",
            test_entry: None,
            test_harness: &[],
            artifact_kind: ArtifactKind::Executable,
            sources: vec![CheckedSource {
                logical_name: "/main.zeo",
                module: "main",
                imports: &imports,
                contents: "fn main() {}",
            }],
            settings: &settings,
        };
        assert_ne!(
            digest(CHECKED_SEMANTIC_SCHEMA, &make("compiler-a")),
            digest(CHECKED_SEMANTIC_SCHEMA, &make("compiler-b"))
        );
    }

    #[test]
    fn object_identity_tracks_backend_inputs_but_not_compiler_identity() {
        let profile = profile();
        let original = NativeObjectIdentity::new(
            Some("toolchain"),
            "generated C",
            &profile,
            ArtifactKind::Executable,
            "debug-root",
        );
        let key = original.key(Some("closure"));
        assert_eq!(key, original.key(Some("closure")));
        assert_ne!(key, original.key(Some("changed closure")));
        assert_ne!(
            key,
            NativeObjectIdentity::new(
                Some("toolchain"),
                "changed C",
                &profile,
                ArtifactKind::Executable,
                "debug-root",
            )
            .key(Some("closure"))
        );
        let mut changed_profile = profile.clone();
        changed_profile.runtime_checks = false;
        assert_ne!(
            key,
            NativeObjectIdentity::new(
                Some("toolchain"),
                "generated C",
                &changed_profile,
                ArtifactKind::Executable,
                "debug-root",
            )
            .key(Some("closure"))
        );
        let mut fast_float_profile = profile.clone();
        fast_float_profile.float_mode = crate::config::FloatMode::Fast;
        assert_ne!(
            key,
            NativeObjectIdentity::new(
                Some("toolchain"),
                "generated C",
                &fast_float_profile,
                ArtifactKind::Executable,
                "debug-root",
            )
            .key(Some("closure"))
        );
        assert_ne!(
            key,
            NativeObjectIdentity::new(
                Some("toolchain"),
                "generated C",
                &profile,
                ArtifactKind::StaticLibrary,
                "debug-root",
            )
            .key(Some("closure"))
        );
        assert_ne!(
            key,
            NativeObjectIdentity::new(
                Some("toolchain"),
                "generated C",
                &profile,
                ArtifactKind::Executable,
                "other-root",
            )
            .key(Some("closure"))
        );
        assert_ne!(
            key,
            NativeObjectIdentity::new(
                Some("other toolchain"),
                "generated C",
                &profile,
                ArtifactKind::Executable,
                "debug-root",
            )
            .key(Some("closure"))
        );
        // Compiler executable identity is intentionally not an object input.
        assert_eq!(key, original.key(Some("closure")));
    }

    #[test]
    fn link_identity_tracks_objects_and_link_inputs() {
        let profile = profile();
        let first = vec![("object-key".into(), "object-digest".into())];
        let second = vec![("object-key".into(), "changed-object-digest".into())];
        let make = |toolchain, objects: &[(String, String)], profile, kind, debug_location| {
            NativeLinkIdentity::new(toolchain, objects, profile, kind, None, debug_location).key()
        };
        let key = make(
            Some("linker"),
            &first,
            &profile,
            ArtifactKind::StaticLibrary,
            "debug-root",
        );
        assert_ne!(
            key,
            make(
                Some("linker"),
                &second,
                &profile,
                ArtifactKind::StaticLibrary,
                "debug-root",
            )
        );
        assert_ne!(
            key,
            make(
                Some("other-linker"),
                &first,
                &profile,
                ArtifactKind::StaticLibrary,
                "debug-root",
            )
        );
        let mut changed_profile = profile.clone();
        changed_profile.lto = crate::config::LtoMode::Thin;
        assert_ne!(
            key,
            make(
                Some("linker"),
                &first,
                &changed_profile,
                ArtifactKind::StaticLibrary,
                "debug-root",
            )
        );
        let mut fast_float_profile = profile.clone();
        fast_float_profile.float_mode = crate::config::FloatMode::Fast;
        assert_ne!(
            key,
            make(
                Some("linker"),
                &first,
                &fast_float_profile,
                ArtifactKind::StaticLibrary,
                "debug-root",
            )
        );
        let obj_base = NativeObjectIdentity::new(
            Some("toolchain"),
            "generated C",
            &profile,
            ArtifactKind::Executable,
            "debug-root",
        );
        let mut linker_only_profile = profile.clone();
        linker_only_profile.linker = crate::config::LinkerPreference::Lld;
        linker_only_profile.incremental_link = true;
        assert_eq!(
            obj_base.key(Some("closure")),
            NativeObjectIdentity::new(
                Some("toolchain"),
                "generated C",
                &linker_only_profile,
                ArtifactKind::Executable,
                "debug-root",
            )
            .key(Some("closure"))
        );
        assert_ne!(
            key,
            make(
                Some("linker"),
                &first,
                &linker_only_profile,
                ArtifactKind::StaticLibrary,
                "debug-root",
            )
        );
        assert_ne!(
            key,
            make(
                Some("linker"),
                &first,
                &profile,
                ArtifactKind::SharedLibrary,
                "debug-root",
            )
        );
        assert_ne!(
            key,
            make(
                Some("linker"),
                &first,
                &profile,
                ArtifactKind::StaticLibrary,
                "other-root",
            )
        );
    }

    #[test]
    fn package_identity_is_stable_for_editable_sources_and_versions_published_sources() {
        let editable = editable_package("dep", "../dep");
        assert_eq!(editable, editable_package("dep", "../dep"));
        assert_ne!(editable, editable_package("dep", "../other"));
        assert_ne!(
            published_package("dep", "registry", "1.0.0"),
            published_package("dep", "registry", "2.0.0")
        );
        let mut contents = BTreeMap::new();
        contents.insert("src/main.zeo".into(), "first".into());
        let first = package_integrity(&contents);
        contents.insert("src/main.zeo".into(), "second".into());
        assert_ne!(first, package_integrity(&contents));
        assert_eq!(editable, editable_package("dep", "../dep"));
    }

    #[test]
    fn generated_names_have_kind_specific_encodings() {
        assert_ne!(generated_symbol("same"), release_adapter_symbol("same"));
        assert_eq!(
            generic_module_alias("module"),
            generic_module_alias("module")
        );
    }
}
