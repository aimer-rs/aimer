//! Platform-neutral asset identity: where an asset comes from, and the
//! stable key derived from it.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

/// Why constructing a stable asset identity failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssetIdError {
    /// The source identity was empty.
    Empty,
    /// The source identity contained a control character.
    ControlCharacter,
}

impl fmt::Display for AssetIdError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("asset identity cannot be empty"),
            Self::ControlCharacter => {
                formatter.write_str("asset identity cannot contain control characters")
            }
        }
    }
}

impl std::error::Error for AssetIdError {}

/// A stable identity derived from an asset's canonical source.
///
/// The identity is deterministic and includes network request headers. It is
/// suitable for manifest keys and cache keys, but is not a cryptographic hash.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AssetId(String);

impl AssetId {
    /// Creates an ID from an already canonical identity string.
    pub fn new(value: impl Into<String>) -> Result<Self, AssetIdError> {
        let value = value.into();
        if value.is_empty() {
            return Err(AssetIdError::Empty);
        }
        if value.chars().any(char::is_control) {
            return Err(AssetIdError::ControlCharacter);
        }
        Ok(Self(value))
    }

    /// Creates an ID from an asset source's canonical identity.
    pub fn from_source(source: &AssetSource) -> Result<Self, AssetIdError> {
        Self::new(source.identity_key())
    }

    /// Returns the canonical identity string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A platform-neutral source for an asset.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum AssetSource {
    /// A path registered in an application bundle or asset manifest.
    Bundled(String),
    /// A host file-system path.
    File(PathBuf),
    /// A network URL and canonicalized request headers.
    Network {
        /// The HTTP or HTTPS URL.
        url: String,
        /// Request headers that participate in source identity.
        headers: BTreeMap<String, String>,
    },
}

impl AssetSource {
    /// Creates a bundled source without performing policy validation.
    pub fn bundled(key: impl Into<String>) -> Self {
        Self::Bundled(key.into())
    }

    /// Creates a file source without performing policy validation.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self::File(path.into())
    }

    /// Creates a network source and normalizes header names for stable identity.
    pub fn network(url: impl Into<String>, headers: BTreeMap<String, String>) -> Self {
        Self::Network {
            url: url.into(),
            headers: canonical_headers(headers),
        }
    }

    fn identity_key(&self) -> String {
        match self {
            Self::Bundled(key) => format!("bundle:{key}"),
            Self::File(path) => format!("file:{}", path.to_string_lossy()),
            Self::Network { url, headers } => {
                let mut identity = format!("network:{url}");
                for (name, value) in headers {
                    identity.push('|');
                    identity.push_str(&name.len().to_string());
                    identity.push(':');
                    identity.push_str(name);
                    identity.push_str(&value.len().to_string());
                    identity.push(':');
                    identity.push_str(value);
                }
                identity
            }
        }
    }
}

fn canonical_headers(headers: BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .into_iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value))
        .collect()
}

/// A source paired with its stable identity.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AssetRef {
    id: AssetId,
    source: AssetSource,
}

impl AssetRef {
    /// Creates a reference whose ID is derived from `source`.
    pub fn new(source: AssetSource) -> Result<Self, AssetIdError> {
        let source = match source {
            AssetSource::Network { url, headers } => AssetSource::network(url, headers),
            source => source,
        };
        let id = AssetId::from_source(&source)?;
        Ok(Self { id, source })
    }

    /// Creates a bundled asset reference.
    pub fn bundled(key: impl Into<String>) -> Result<Self, AssetIdError> {
        Self::new(AssetSource::bundled(key))
    }

    /// Returns the stable source identity.
    pub fn id(&self) -> &AssetId {
        &self.id
    }

    /// Returns the source used to resolve the asset.
    pub fn source(&self) -> &AssetSource {
        &self.source
    }
}

