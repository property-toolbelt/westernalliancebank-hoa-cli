//! Non-secret settings (`~/.config/wabhoa/config.json`).
//!
//! The portal password and the cached session cookies are never here: see
//! [`crate::credentials`].

use pk_cli_config::profile::{Profiles, StoredProfile};
use pk_cli_core::CliError;
use serde::{Deserialize, Serialize};

/// The Western Alliance Bank community-association payment portal.
///
/// Alliance Association Bank (`pay.allianceassociationbank.com`) runs the same
/// ServiceStack application under a different brand, so pointing `base_url` at
/// it is expected to work — hence the setting.
pub const DEFAULT_BASE_URL: &str = "https://pay.westernalliancebank.com";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    /// Override the portal base URL (default [`DEFAULT_BASE_URL`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,

    /// The portal login email from before profiles. It is the one of the profile that
    /// adopted that sign-in, and is kept as that one's, since the release before
    /// profiles reads it with the same password. No other profile reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,

    /// Re-authenticate automatically when the portal expires the session,
    /// instead of failing with exit 3. Defaults to on.
    ///
    /// This portal expires sessions within a day, and the password needed to
    /// mint a new one is already in the keychain — so the default spares the
    /// user a manual `auth login` most days. Set it to `false` to require an
    /// explicit login, which is the right choice if you'd rather the password
    /// only leave the keychain when you say so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_login: Option<bool>,

    /// The profiles, one for each portal login. Everything above but `username` is
    /// shared by all.
    #[serde(default, skip_serializing_if = "Profiles::is_empty")]
    pub profiles: Profiles,
}

/// What the config keeps for one profile.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// The portal login email, an identity label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
}

impl Config {
    pub fn base_url(&self) -> String {
        self.base_url
            .clone()
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
    }

    /// The login email `profile` signs in with: its own, or the one from before
    /// profiles where it adopted that sign-in. No variable supplies one.
    pub fn username(&self, profile: &StoredProfile) -> Result<Option<String>, CliError> {
        let own: Settings = self.profiles.settings(profile.name())?;
        let earlier = || {
            let adopted = profile.legacy_credential().is_some();
            self.username.clone().filter(|_| adopted)
        };
        Ok(own.username.or_else(earlier))
    }

    /// Whether to re-authenticate automatically on session expiry.
    pub fn auto_login(&self) -> bool {
        self.auto_login.unwrap_or(true)
    }
}

/// Config keys settable via `wabhoa config set <key> <value>`.
pub const KNOWN_KEYS: &[&str] = &["base_url", "username", "auto_login"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_login_defaults_on_but_is_overridable() {
        assert!(Config::default().auto_login());
        let off = Config {
            auto_login: Some(false),
            ..Default::default()
        };
        assert!(!off.auto_login());
    }

    #[test]
    fn base_url_falls_back_to_the_default_portal() {
        assert_eq!(Config::default().base_url(), DEFAULT_BASE_URL);
        let other = Config {
            base_url: Some("https://pay.allianceassociationbank.com".into()),
            ..Default::default()
        };
        assert_eq!(other.base_url(), "https://pay.allianceassociationbank.com");
    }
}
