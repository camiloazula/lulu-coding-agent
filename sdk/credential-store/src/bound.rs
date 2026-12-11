//! A provider key bound to the address it was entered for.
//!
//! The keyring holds one entry per provider name, and a config file says only
//! that the entry exists. Which server the key was meant for would then be
//! inferred from the file, and two lulu processes can leave the file at one
//! address while the entry holds a key entered for another. So the entry's
//! secret is not the bare key: it is the key with the address it was entered
//! for, in one small versioned text ([`BoundKey::encode`], [`BoundKey::decode`],
//! the only place that knows the format). The store keeps its string API.
//!
//! ```text
//! lulu-key/1\n
//! <protocol>\n
//! -\n                  (no base_url: the protocol's own cloud)
//! =<base_url>\n        (or: the base_url as given)
//! <the key, to the end, whatever it holds>
//! ```
//!
//! This crate knows nothing of providers' config: a caller builds the
//! [`KeyAddress`] (the `config` crate normalises the `base_url` and resolves the
//! protocol) and compares it. An entry that does not decode (a bare key, a
//! tampered value, a version this build does not know) is [`BindError`]: the
//! caller refuses it and never uses what it cannot read. Nothing here ever
//! prints a key: `Debug` and every error text hold the address and never the
//! secret.

use std::fmt;

use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroize;

/// The first line of every bound secret, and so its format version.
const HEADER: &str = "lulu-key/1";

/// Where a key goes: the `base_url` it was entered for (`None`: the protocol's
/// own cloud) and the wire protocol, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyAddress {
    /// The address as the caller normalised it; `None` is the official endpoint.
    pub base_url: Option<String>,
    /// The resolved protocol (`anthropic`, `openai`).
    pub protocol: String,
}

/// A key with the address it was entered for.
#[derive(Clone)]
pub struct BoundKey {
    key: SecretString,
    address: KeyAddress,
}

/// Why a stored secret was not read as a bound key. The text holds no secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindError {
    /// Not in the format: a bare key from before keys were bound, a value
    /// something else wrote, or a damaged one. It is never used.
    Unrecognised,
    /// A version of the format a newer lulu wrote.
    NewerVersion,
    /// An address that cannot be written down (a line break in the protocol or
    /// the `base_url`, an empty protocol): nothing is stored.
    BadAddress,
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unrecognised => "the saved key is not in the format lulu writes",
            Self::NewerVersion => "the saved key was written by a newer lulu",
            Self::BadAddress => "the address of the key cannot be recorded",
        })
    }
}

impl std::error::Error for BindError {}

impl BoundKey {
    /// `key`, bound to `address`.
    #[must_use]
    pub fn new(key: SecretString, address: KeyAddress) -> Self {
        Self { key, address }
    }

    /// The key.
    #[must_use]
    pub fn key(&self) -> &SecretString {
        &self.key
    }

    /// The address the key was entered for.
    #[must_use]
    pub fn address(&self) -> &KeyAddress {
        &self.address
    }

    /// Take the key out.
    #[must_use]
    pub fn into_key(self) -> SecretString {
        self.key
    }

    /// The text kept in the keyring: the header, the address and the key.
    /// Refused (`BadAddress`) for an address that holds a line break, which the
    /// format could not tell from its own.
    pub fn encode(&self) -> Result<SecretString, BindError> {
        let KeyAddress { base_url, protocol } = &self.address;
        let plain = |text: &str| !text.contains(['\n', '\r']);
        let valid = !protocol.is_empty()
            && plain(protocol)
            && base_url
                .as_deref()
                .is_none_or(|url| !url.is_empty() && plain(url));
        if !valid {
            return Err(BindError::BadAddress);
        }
        // Sized exactly: growing would leave an unwiped copy behind.
        let url_len = base_url.as_ref().map_or(0, String::len);
        let mut text = String::with_capacity(
            HEADER.len() + protocol.len() + url_len + self.key.expose_secret().len() + 4,
        );
        text.push_str(HEADER);
        text.push('\n');
        text.push_str(protocol);
        text.push('\n');
        match base_url {
            Some(url) => {
                text.push('=');
                text.push_str(url);
            }
            None => text.push('-'),
        }
        text.push('\n');
        text.push_str(self.key.expose_secret());
        let exact: Box<str> = text.as_str().into();
        text.zeroize();
        Ok(SecretString::new(exact))
    }

    /// Read what [`BoundKey::encode`] wrote. Anything else is an error, and the
    /// caller does not use it.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn decode(stored: &SecretString) -> Result<Self, BindError> {
        let text = stored.expose_secret();
        let (header, rest) = text.split_once('\n').ok_or(BindError::Unrecognised)?;
        if header != HEADER {
            // A version this build does not know is a later one only if it is a
            // number above this one: `lulu-key/0` and the like are damage.
            let later = header
                .strip_prefix("lulu-key/")
                .filter(|version| {
                    !version.is_empty()
                        && version.len() < 10
                        && version.bytes().all(|b| b.is_ascii_digit())
                })
                .and_then(|version| version.parse::<u32>().ok())
                .is_some_and(|version| version > 1);
            return Err(if later {
                BindError::NewerVersion
            } else {
                BindError::Unrecognised
            });
        }
        let (protocol, rest) = rest.split_once('\n').ok_or(BindError::Unrecognised)?;
        let (url, key) = rest.split_once('\n').ok_or(BindError::Unrecognised)?;
        let base_url = match url.strip_prefix('=') {
            Some(url) if !url.is_empty() => Some(url.to_string()),
            None if url == "-" => None,
            _ => return Err(BindError::Unrecognised),
        };
        if protocol.is_empty() || protocol.contains('\r') {
            return Err(BindError::Unrecognised);
        }
        Ok(Self {
            key: SecretString::new(key.into()),
            address: KeyAddress {
                base_url,
                protocol: protocol.to_string(),
            },
        })
    }
}

/// The address only: never the key.
impl fmt::Debug for BoundKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BoundKey")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}
