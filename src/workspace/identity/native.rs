use super::{
    NATIVE_LINK_SCHEMA, NATIVE_OBJECT_BASE_SCHEMA, NATIVE_OBJECT_SCHEMA, canonical, digest,
};
use crate::config::{ArtifactKind, CompileProfile, Profile};
use serde::Serialize;
use std::ffi::OsStr;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_map_inputs: Option<&'a [(std::path::PathBuf, i64)]>,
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
                debug_map_inputs: None,
            },
        }
    }

    pub(crate) fn with_debug_map_inputs(mut self, inputs: &'a [(std::path::PathBuf, i64)]) -> Self {
        self.value.debug_map_inputs = (!inputs.is_empty()).then_some(inputs);
        self
    }

    pub(crate) fn encoding(&self) -> Vec<u8> {
        canonical(NATIVE_LINK_SCHEMA, &self.value)
    }

    pub(crate) fn key(&self) -> String {
        crate::fingerprint::bytes(&self.encoding())
    }
}
