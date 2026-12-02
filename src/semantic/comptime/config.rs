use std::collections::BTreeMap;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Settings {
    #[serde(skip)]
    pub cancellation: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub pointer_bits: u8,
    pub atomic32: bool,
    pub single_threaded: bool,
    pub platform: crate::config::Platform,
    pub world: Option<String>,
    pub wit_identity: Option<String>,
    pub steps: u64,
    pub memory: u64,
    pub milliseconds: u64,
    pub inputs: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cancellation: std::sync::Arc::default(),
            pointer_bits: u8::try_from(usize::BITS).expect("pointer bits fit in u8"),
            atomic32: cfg!(any(
                target_arch = "x86",
                target_arch = "x86_64",
                target_arch = "aarch64"
            )),
            single_threaded: false,
            platform: crate::config::Platform::Host,
            world: None,
            wit_identity: None,
            steps: 100_000,
            memory: 16 * 1024 * 1024,
            milliseconds: 1000,
            inputs: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Applies target platform defaults and checks explicit CLI overrides.
    ///
    /// # Errors
    /// Returns an error if pointer-width or atomics flags conflict with `platform`.
    pub fn apply_platform(
        &mut self,
        platform: crate::config::Platform,
        explicit_pointer_bits: bool,
        explicit_atomics: bool,
    ) -> Result<(), String> {
        self.platform = platform;
        match self.platform {
            crate::config::Platform::Host => {}
            crate::config::Platform::Wasm32Wasip3 => {
                if explicit_pointer_bits && self.pointer_bits != 32 {
                    return Err(format!(
                        "{} requires 32-bit pointers",
                        self.platform.as_str()
                    ));
                }
                if explicit_atomics && self.atomic32 {
                    return Err(format!(
                        "{} does not offer shared 32-bit atomics",
                        self.platform.as_str()
                    ));
                }
                self.pointer_bits = 32;
                self.atomic32 = false;
            }
            crate::config::Platform::Wasm32Freestanding => {
                if explicit_pointer_bits && self.pointer_bits != 32 {
                    return Err(format!(
                        "{} requires 32-bit pointers",
                        self.platform.as_str()
                    ));
                }
                if explicit_atomics && self.atomic32 {
                    return Err(format!(
                        "{} does not offer shared 32-bit atomics",
                        self.platform.as_str()
                    ));
                }
                self.pointer_bits = 32;
                self.atomic32 = false;
                self.single_threaded = true;
            }
            crate::config::Platform::Wasm64Freestanding => {
                if explicit_pointer_bits && self.pointer_bits != 64 {
                    return Err("wasm64-freestanding requires 64-bit pointers".into());
                }
                if explicit_atomics && self.atomic32 {
                    return Err("wasm64-freestanding does not offer shared 32-bit atomics".into());
                }
                self.pointer_bits = 64;
                self.atomic32 = false;
                self.single_threaded = true;
            }
        }
        self.validate()
    }

    /// Updates target-specific comptime settings from a manifest target.
    ///
    /// # Errors
    /// Returns an error if a single-threaded target is combined with shared atomics or invalid flags.
    #[cfg(feature = "host")]
    pub fn select_target(
        &mut self,
        target: &crate::config::Target,
        explicit_pointer_bits: bool,
        explicit_atomics: bool,
    ) -> Result<(), String> {
        self.world.clone_from(&target.world);
        self.wit_identity = None;
        if target.single_threaded {
            if explicit_atomics && self.atomic32 {
                return Err(
                    "single-threaded target cannot be combined with --target-atomics 32".into(),
                );
            }
            self.single_threaded = true;
            self.atomic32 = false;
        }
        self.apply_platform(
            target.effective_platform(),
            explicit_pointer_bits,
            explicit_atomics,
        )
    }

    #[must_use]
    pub fn cancelled(&self) -> bool {
        self.cancellation.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Validates configured pointer width, threading mode, and input sizes.
    ///
    /// # Errors
    /// Returns an error if any setting violates Zeo's comptime target limits.
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.pointer_bits, 16 | 32 | 64) {
            return Err("target pointer bits must be 16, 32 or 64".into());
        }
        if self.single_threaded && self.atomic32 {
            return Err("--single-threaded cannot be combined with --target-atomics 32".into());
        }
        if self.inputs.values().any(|text| text.len() > 4096) {
            return Err("comptime input exceeds 4096 bytes".into());
        }
        Ok(())
    }

    /// Applies one `--target-*` or `--comptime-*` CLI flag.
    ///
    /// # Errors
    /// Returns an error if `value` is not valid UTF-8, exceeds limits, or fails parsing.
    pub fn option(&mut self, name: &str, value: &std::ffi::OsStr) -> Result<(), String> {
        use std::io::Read as _;
        let value = value.to_str().ok_or("comptime options must be UTF-8")?;
        if name == "--target-atomics" {
            self.atomic32 = match value {
                "none" => false,
                "32" => true,
                _ => return Err("target atomics must be none or 32".into()),
            };
            return Ok(());
        }
        if name == "--comptime-input" {
            let (name, path) = value
                .split_once('=')
                .ok_or("--comptime-input expects NAME=FILE")?;
            if name.is_empty()
                || !name.bytes().enumerate().all(|(i, b)| {
                    b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
                })
            {
                return Err("comptime input needs an identifier".into());
            }
            let mut contents = String::new();
            std::fs::File::open(path)
                .map_err(|e| format!("comptime input {name}: {e}"))?
                .take(4097)
                .read_to_string(&mut contents)
                .map_err(|e| e.to_string())?;
            if contents.len() > 4096 {
                return Err("comptime input exceeds 4096 bytes".into());
            }
            if self.inputs.insert(name.into(), contents).is_some() {
                return Err(format!("duplicate comptime input '{name}'"));
            }
            return Ok(());
        }
        let number: u64 = value
            .parse()
            .map_err(|_| format!("{name} expects a nonnegative integer"))?;
        match name {
            "--target-pointer-bits" if matches!(number, 16 | 32 | 64) => {
                self.pointer_bits =
                    u8::try_from(number).map_err(|_| "target pointer bits must be 16, 32 or 64")?;
            }
            "--target-pointer-bits" => {
                return Err("target pointer bits must be 16, 32 or 64".into());
            }
            "--comptime-steps" => self.steps = number,
            "--comptime-memory" => self.memory = number,
            "--comptime-ms" => self.milliseconds = number,
            _ => return Err("unknown comptime option".into()),
        }
        Ok(())
    }
}
