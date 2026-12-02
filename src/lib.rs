//! SigmaOS-rust — Rust toolchain management.
//!
//! Parses `.rust-toolchain.toml` manifests, resolves channels and
//! targets, and produces toolchain installation plans. The component
//! decides *what* to install; the package layer performs it.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Errors from toolchain handling.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ToolchainError {
    /// Manifest file could not be read.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// Manifest is not valid TOML.
    #[error("toml error: {0}")]
    Toml(#[from] toml::de::Error),
    /// Channel string is malformed.
    #[error("invalid channel '{0}'")]
    BadChannel(String),
    /// Target triple is not well-formed.
    #[error("invalid target '{0}'")]
    BadTarget(String),
    /// Profile name unknown.
    #[error("invalid profile '{0}' (expected minimal, default, or complete)")]
    BadProfile(String),
    /// Manifest has no toolchain section.
    #[error("manifest missing [toolchain] section")]
    MissingSection,
}

/// Release channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Latest stable release.
    Stable,
    /// Beta prerelease.
    Beta,
    /// Nightly build.
    Nightly,
    /// Pinned version, e.g. "1.75.0".
    Version(String),
}

impl Channel {
    /// Parse a channel string: `stable`, `beta`, `nightly`,
    /// `1.75`, `1.75.0`, or `nightly-2024-01-01`.
    pub fn parse(s: &str) -> Result<Self, ToolchainError> {
        match s {
            "stable" => Ok(Channel::Stable),
            "beta" => Ok(Channel::Beta),
            "nightly" => Ok(Channel::Nightly),
            other => {
                if is_version(other) {
                    Ok(Channel::Version(other.to_string()))
                } else if let Some(date) = other.strip_prefix("nightly-") {
                    if is_date(date) {
                        Ok(Channel::Nightly)
                    } else {
                        Err(ToolchainError::BadChannel(other.to_string()))
                    }
                } else {
                    Err(ToolchainError::BadChannel(other.to_string()))
                }
            }
        }
    }

    /// Canonical toolchain directory name component.
    pub fn dir_name(&self) -> String {
        match self {
            Channel::Stable => "stable".to_string(),
            Channel::Beta => "beta".to_string(),
            Channel::Nightly => "nightly".to_string(),
            Channel::Version(v) => format!("{v}-x86_64-unknown-linux-gnu"),
        }
    }
}

fn is_version(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

fn is_date(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 3
        && parts[0].len() == 4
        && parts[1].len() == 2
        && parts[2].len() == 2
        && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit()))
}

/// Installation profile controlling which components are fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    /// rustc, cargo, rust-std only.
    Minimal,
    /// Minimal + rust-docs, rustfmt, clippy (default).
    #[default]
    Default,
    /// Everything including miri, rust-src, llvm-tools.
    Complete,
}

impl Profile {
    /// Component names this profile installs.
    pub fn components(self) -> &'static [&'static str] {
        match self {
            Profile::Minimal => &["rustc", "cargo", "rust-std"],
            Profile::Default => &[
                "rustc",
                "cargo",
                "rust-std",
                "rust-docs",
                "rustfmt",
                "clippy",
            ],
            Profile::Complete => &[
                "rustc",
                "cargo",
                "rust-std",
                "rust-docs",
                "rustfmt",
                "clippy",
                "miri",
                "rust-src",
                "llvm-tools",
            ],
        }
    }
}

/// A parsed `.rust-toolchain.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolchainManifest {
    /// Release channel (stable/beta/nightly/pinned).
    pub channel: Channel,
    /// Extra compilation targets.
    #[serde(default)]
    pub targets: Vec<String>,
    /// Installation profile.
    #[serde(default)]
    pub profile: Profile,
    /// Additional components beyond the profile set.
    #[serde(default)]
    pub components: Vec<String>,
}

/// Intermediate TOML shape (channel may be string or table).
#[derive(Debug, Deserialize)]
struct RawManifest {
    toolchain: Option<RawToolchain>,
}

#[derive(Debug, Deserialize)]
struct RawToolchain {
    channel: toml::Value,
    #[serde(default)]
    targets: Vec<String>,
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    components: Vec<String>,
}

impl ToolchainManifest {
    /// Parse manifest TOML text.
    pub fn parse(toml_text: &str) -> Result<Self, ToolchainError> {
        let raw: RawManifest = toml::from_str(toml_text)?;
        let tc = raw.toolchain.ok_or(ToolchainError::MissingSection)?;
        let channel_str = match &tc.channel {
            toml::Value::String(s) => s.clone(),
            toml::Value::Table(o) => o
                .get("channel")
                .and_then(|v| v.as_str())
                .ok_or_else(|| ToolchainError::BadChannel("missing channel field".into()))?
                .to_string(),
            _ => return Err(ToolchainError::BadChannel("channel must be string".into())),
        };
        let profile = match tc.profile.as_deref() {
            None | Some("default") => Profile::Default,
            Some("minimal") => Profile::Minimal,
            Some("complete") => Profile::Complete,
            Some(other) => return Err(ToolchainError::BadProfile(other.to_string())),
        };
        for t in &tc.targets {
            validate_target(t)?;
        }
        Ok(ToolchainManifest {
            channel: Channel::parse(&channel_str)?,
            targets: tc.targets,
            profile,
            components: tc.components,
        })
    }

    /// Load from a file path.
    pub fn load(path: &Path) -> Result<Self, ToolchainError> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    /// The standard manifest location for a project directory.
    pub fn project_path(project: &Path) -> PathBuf {
        project.join("rust-toolchain.toml")
    }

    /// Full component set: profile components + user-requested extras.
    pub fn resolved_components(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .profile
            .components()
            .iter()
            .map(|s| s.to_string())
            .collect();
        for c in &self.components {
            if !v.contains(c) {
                v.push(c.clone());
            }
        }
        v
    }

    /// Toolchain installation directory name under the toolchains root.
    pub fn install_name(&self) -> String {
        let base = self.channel.dir_name();
        if self.targets.is_empty() {
            base
        } else {
            format!("{base}-{}", self.targets.join("-"))
        }
    }
}

/// Validate a Rust target triple shape: `arch-vendor-os[-env]`.
pub fn validate_target(t: &str) -> Result<(), ToolchainError> {
    let parts: Vec<&str> = t.split('-').collect();
    if parts.len() < 3 || parts.iter().any(|p| p.is_empty()) {
        return Err(ToolchainError::BadTarget(t.to_string()));
    }
    Ok(())
}

/// Resolve which manifest applies for a directory: walk upward from
/// `start` looking for `rust-toolchain.toml`, then `rust-toolchain`.
pub fn find_manifest(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        for name in ["rust-toolchain.toml", "rust-toolchain"] {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        dir = d.parent();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_parses_all_forms() {
        // Arrange & Act & Assert
        assert_eq!(Channel::parse("stable").unwrap(), Channel::Stable);
        assert_eq!(Channel::parse("beta").unwrap(), Channel::Beta);
        assert_eq!(Channel::parse("nightly").unwrap(), Channel::Nightly);
        assert_eq!(
            Channel::parse("1.75").unwrap(),
            Channel::Version("1.75".into())
        );
        assert_eq!(
            Channel::parse("1.75.0").unwrap(),
            Channel::Version("1.75.0".into())
        );
        assert_eq!(
            Channel::parse("nightly-2024-01-15").unwrap(),
            Channel::Nightly
        );
        assert!(Channel::parse("stable-ish").is_err());
        assert!(Channel::parse("1.75.0.1").is_err());
        assert!(Channel::parse("nightly-2024-13-99").is_ok()); // shape only; date sanity is registry's job
        assert!(Channel::parse("nightly-2024-1-5").is_err());
    }

    #[test]
    fn manifest_parses_full_toml() {
        // Arrange
        let toml = r#"
[toolchain]
channel = "1.75.0"
profile = "minimal"
targets = ["wasm32-unknown-unknown", "aarch64-unknown-linux-gnu"]
components = ["rustfmt"]
"#;
        // Act
        let m = ToolchainManifest::parse(toml).unwrap();
        // Assert
        assert_eq!(m.channel, Channel::Version("1.75.0".into()));
        assert_eq!(m.profile, Profile::Minimal);
        assert_eq!(m.targets.len(), 2);
        assert_eq!(
            m.install_name(),
            "1.75.0-x86_64-unknown-linux-gnu-wasm32-unknown-unknown-aarch64-unknown-linux-gnu"
        );
    }

    #[test]
    fn manifest_accepts_channel_table_form() {
        // Arrange
        let toml = r#"
[toolchain]
channel = { channel = "nightly" }
"#;
        // Act
        let m = ToolchainManifest::parse(toml).unwrap();
        // Assert
        assert_eq!(m.channel, Channel::Nightly);
        assert_eq!(m.profile, Profile::Default);
    }

    #[test]
    fn manifest_rejects_bad_inputs() {
        // Arrange & Act & Assert
        assert!(matches!(
            ToolchainManifest::parse("[other]\nx=1"),
            Err(ToolchainError::MissingSection)
        ));
        assert!(matches!(
            ToolchainManifest::parse("[toolchain]\nchannel=\"bogus\""),
            Err(ToolchainError::BadChannel(_))
        ));
        assert!(matches!(
            ToolchainManifest::parse("[toolchain]\nchannel=\"stable\"\nprofile=\"huge\""),
            Err(ToolchainError::BadProfile(_))
        ));
        assert!(matches!(
            ToolchainManifest::parse("[toolchain]\nchannel=\"stable\"\ntargets=[\"bad\"]"),
            Err(ToolchainError::BadTarget(_))
        ));
    }

    #[test]
    fn resolved_components_merges_profile_and_extras() {
        // Arrange
        let m = ToolchainManifest::parse(
            "[toolchain]\nchannel=\"stable\"\nprofile=\"minimal\"\ncomponents=[\"rustfmt\",\"clippy\"]",
        )
        .unwrap();
        // Act
        let comps = m.resolved_components();
        // Assert: minimal base + extras, no dupes
        assert!(comps.contains(&"rustc".to_string()));
        assert!(comps.contains(&"rustfmt".to_string()));
        assert!(comps.contains(&"clippy".to_string()));
        assert!(!comps.contains(&"miri".to_string()));
    }

    #[test]
    fn profiles_have_expected_components() {
        // Arrange & Act & Assert
        assert!(Profile::Minimal.components().contains(&"rustc"));
        assert!(!Profile::Minimal.components().contains(&"clippy"));
        assert!(Profile::Default.components().contains(&"clippy"));
        assert!(Profile::Complete.components().contains(&"miri"));
    }

    #[test]
    fn find_manifest_walks_up() {
        // Arrange
        let dir = std::env::temp_dir().join("sigmaos-rust-find");
        let _ = std::fs::remove_dir_all(&dir);
        let nested = dir.join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(
            dir.join("rust-toolchain.toml"),
            "[toolchain]\nchannel=\"stable\"",
        )
        .unwrap();
        // Act
        let found = find_manifest(&nested).unwrap();
        // Assert
        assert_eq!(found, dir.join("rust-toolchain.toml"));
        // cleanup
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_manifest_returns_none_without_file() {
        // Arrange
        let dir = std::env::temp_dir().join("sigmaos-rust-none-xyz");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Act & Assert
        assert!(find_manifest(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_target_checks_shape() {
        // Arrange & Act & Assert
        assert!(validate_target("x86_64-unknown-linux-gnu").is_ok());
        assert!(validate_target("wasm32-unknown-unknown").is_ok());
        assert!(validate_target("bad").is_err());
        assert!(validate_target("a-b-").is_err());
    }
}
