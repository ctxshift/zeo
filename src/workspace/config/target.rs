use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Platform {
    #[default]
    Host,
    Wasm32Wasip3,
    Wasm32Freestanding,
    Wasm64Freestanding,
}

impl Platform {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Wasm32Wasip3 => "wasm32-wasip3",
            Self::Wasm32Freestanding => "wasm32-freestanding",
            Self::Wasm64Freestanding => "wasm64-freestanding",
        }
    }

    pub fn is_wasm(self) -> bool {
        matches!(
            self,
            Self::Wasm32Wasip3 | Self::Wasm32Freestanding | Self::Wasm64Freestanding
        )
    }

    pub fn is_freestanding_wasm(self) -> bool {
        matches!(self, Self::Wasm32Freestanding | Self::Wasm64Freestanding)
    }

    pub fn requires_package_c_backend(self) -> bool {
        matches!(self, Self::Wasm32Wasip3)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "host" => Ok(Self::Host),
            "wasm32-wasip3" => Ok(Self::Wasm32Wasip3),
            "wasm32-freestanding" => Ok(Self::Wasm32Freestanding),
            "wasm64-freestanding" => Ok(Self::Wasm64Freestanding),
            _ => Err(format!(
                "unsupported platform '{text}'; expected host, wasm32-wasip3, wasm32-freestanding, or wasm64-freestanding"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactKind {
    #[default]
    Executable,
    StaticLibrary,
    SharedLibrary,
    Component,
}

impl ArtifactKind {
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "executable" => Ok(Self::Executable),
            "static-library" => Ok(Self::StaticLibrary),
            "shared-library" => Ok(Self::SharedLibrary),
            "component" => Ok(Self::Component),
            _ => Err(format!(
                "unsupported target kind '{text}'; expected executable, static-library, shared-library, or component"
            )),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Executable => {
                if cfg!(windows) {
                    "exe"
                } else {
                    "bin"
                }
            }
            Self::StaticLibrary => {
                if cfg!(windows) {
                    "lib"
                } else {
                    "a"
                }
            }
            Self::SharedLibrary => {
                if cfg!(windows) {
                    "dll"
                } else {
                    "so"
                }
            }
            Self::Component => "wasm",
        }
    }
}

pub(crate) fn command_world_version(world: &str) -> Option<&str> {
    match world {
        "wasi:cli/command@0.3.0" => Some("0.3.0"),
        "wasi:cli/command@0.3.1" => Some("0.3.1"),
        _ => None,
    }
}
