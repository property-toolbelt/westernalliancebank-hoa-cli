//! One profile's portal account, as one command uses it: its stored sign-in, and the one
//! place that sends its password.

use std::cell::RefCell;

use pk_cli_auth::password_guard::{send_password, PasswordBlock, Sender, Why};
use pk_cli_auth::profile::store_renewal;
use pk_cli_auth::reauth::RunRenewal;
use pk_cli_config::profile::{ProfileName, Profiles, StoredProfile};
use pk_cli_config::ConfigStore;
use pk_cli_core::{CliError, Reason};

use crate::client::Portal;
use crate::commands::HISTORY_PAGE;
use crate::config::Config;
use crate::credentials::{adopted, Credentials, Need, Sensitive, Store};
use crate::BIN;

/// The account of the profile a command was started with.
pub struct Account<'a> {
    pub store: &'a Store,
    config: &'a ConfigStore,
    cfg: &'a Config,
    pub profile: StoredProfile,
    username: Option<String>,
    /// Whose a sign-in is that does not say: the username from before profiles, for the
    /// profile that adopted it.
    earlier: Option<String>,
    /// The session this command reads with, and whose it is.
    session: RefCell<Option<Credentials>>,
    /// The sign-in as this command has read or written it last, under the lock: what
    /// the next write is compared with.
    written: RefCell<Credentials>,
    /// This command's one renewal: one that failed is not tried again.
    renewal: RunRenewal,
    /// `--quiet`: no line that the password goes out.
    quiet: bool,
}

/// Seconds since 1970.
pub fn now() -> u64 {
    // The tests' clock, to reach the pause after an unknown outcome; in a build with the
    // feature `test-keys` alone, which no release has.
    #[cfg(feature = "test-keys")]
    if let Some(t) = std::env::var("WABHOA_TEST_NOW")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return t;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl<'a> Account<'a> {
    pub fn new(
        store: &'a Store,
        config: &'a ConfigStore,
        cfg: &'a Config,
        profile: StoredProfile,
        quiet: bool,
    ) -> Result<Self, CliError> {
        Ok(Self {
            username: cfg.username(&profile)?,
            earlier: cfg.username.clone().filter(|_| adopted(&profile)),
            store,
            config,
            cfg,
            profile,
            session: RefCell::default(),
            written: RefCell::default(),
            renewal: RunRenewal::new(),
            quiet,
        })
    }

    pub fn name(&self) -> &ProfileName {
        self.profile.name()
    }

    pub fn configured_username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// The portal username, for a command that signs in.
    pub fn username(&self) -> Result<&str, CliError> {
        self.username.as_deref().ok_or_else(|| {
            let name = self.name();
            let unread = match std::env::var_os("WABHOA_USERNAME") {
                Some(_) => "; $WABHOA_USERNAME is no longer read",
                None => "",
            };
            CliError::Usage(format!(
                "no portal username is configured for profile `{name}`{unread}"
            ))
            .with_remedy(format!(
                "run `{BIN} config set username <EMAIL> --profile {name}`"
            ))
        })
    }

    fn profiles(&self) -> Result<Profiles, CliError> {
        Ok(self.config.load::<Config>()?.profiles)
    }

    /// Refuse a sign-in stored for another username than the one configured now: its
    /// session is another account's, and its password would go out under the wrong name.
    pub fn check_owner(&self, stored: &Credentials) -> Result<(), CliError> {
        let theirs = stored.beside.username.as_ref().or(self.earlier.as_ref());
        let (Some(theirs), Some(now)) = (theirs, &self.username) else {
            return Ok(());
        };
        if stored.no_secret() {
            return Ok(());
        }
        if theirs.eq_ignore_ascii_case(now) {
            return Ok(());
        }
        let name = self.name();
        Err(CliError::Auth(format!(
            "the sign-in stored for profile `{name}` is of another username than the one \
             configured for it now; nothing was sent"
        ))
        .because(Reason::AccountMismatch)
        .with_remedy(format!(
            "store the password of this username with `{BIN} auth login --overwrite --profile \
             {name}`, or set the earlier username again with `{BIN} config set username <EMAIL> \
             --profile {name}`"
        )))
    }

    /// Write into an entry from before profiles whose it is, before `config` changes the
    /// name that says so now.
    pub fn record_owner(&self) -> Result<(), CliError> {
        let Some(owner) = &self.earlier else {
            return Ok(());
        };
        if !self
            .stored()
            .map(|c| c.beside.username.is_none() && !c.no_secret())?
        {
            return Ok(());
        }
        self.update(|c| {
            c.beside.username.get_or_insert_with(|| owner.clone());
            Ok(())
        })
    }

    /// All that is stored, without the lock: to look at, not to write back.
    pub fn stored(&self) -> Result<Credentials, CliError> {
        self.store.get(&self.profile, Need::All)
    }

    /// All that is stored, to change. The lock is held.
    pub fn latest(&self) -> Result<Credentials, CliError> {
        let latest = self.stored()?;
        *self.written.borrow_mut() = latest.clone();
        Ok(latest)
    }

    /// Write what differs from [`latest`](Self::latest) or the last write, while the
    /// profile is still there. The lock is held.
    pub fn put(&self, creds: &Credentials) -> Result<(), CliError> {
        store_renewal(
            || self.profiles(),
            &self.profile,
            |_| self.store.put(&self.profile, &self.written.borrow(), creds),
        )?;
        *self.written.borrow_mut() = creds.clone();
        *self.session.borrow_mut() = Some(creds.clone());
        Ok(())
    }

    /// Change the sign-in as it is stored now, under the lock: what another command
    /// stored meanwhile stays.
    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut Credentials) -> Result<T, CliError>,
    ) -> Result<T, CliError> {
        self.store.lock.hold(|| {
            let mut latest = self.latest()?;
            let done = change(&mut latest)?;
            self.put(&latest)?;
            Ok(done)
        })
    }

    /// The portal with no session, for a sign-in.
    pub fn portal(&self) -> Result<Portal, CliError> {
        crate::credentials::test_portal_only(&self.cfg.base_url())?;
        Portal::new(self.cfg.base_url())
    }

    /// The stored session, which must be this profile's username's.
    fn session(&self) -> Result<Option<Sensitive>, CliError> {
        if self.session.borrow().is_none() {
            let stored = self.store.get(&self.profile, Need::Session)?;
            *self.session.borrow_mut() = Some(stored);
        }
        let held = self.session.borrow();
        let held = held.as_ref().expect("read just above");
        self.check_owner(held)?;
        Ok(held.session.clone())
    }

    /// The portal with the stored session.
    pub fn client(&self) -> Result<Portal, CliError> {
        // First, so a refused URL costs no keychain read.
        self.portal()?;
        let session = self.session()?.ok_or_else(|| {
            CliError::Auth("no portal session is stored".into())
                .because(Reason::NoCredential)
                .with_remedy(format!("run `{BIN} auth login --profile <NAME>`"))
        })?;
        Portal::with_session(self.cfg.base_url(), session.expose())
    }

    /// Run `op` with the stored session, signing in again once when the portal says that
    /// it ended. **Reads only**: `op` can run twice.
    pub fn read<T>(&self, op: impl Fn(&Portal) -> Result<T, CliError>) -> Result<T, CliError> {
        let run = || {
            let portal = self.client()?;
            let done = op(&portal);
            if !done.as_ref().is_err_and(CliError::is_auth) {
                self.keep_rotated(&portal);
            }
            done
        };
        self.renewal.with_reauth(run, || self.sign_in_again())
    }

    /// Store the session cookies the portal changed during a read, while the ones it
    /// started with are still the stored ones. A read does not fail for it.
    fn keep_rotated(&self, portal: &Portal) {
        let Ok(used) = self.session() else { return };
        let now = portal.session_bundle().map(|s| Sensitive::new(s.expose()));
        if now.is_none() || now == used {
            return;
        }
        let _ = self.store.lock.try_hold(|| {
            let before = self.store.get(&self.profile, Need::Session)?;
            if before.session != used {
                return Ok(());
            }
            let mut after = before.clone();
            after.session = now;
            store_renewal(
                || self.profiles(),
                &self.profile,
                |_| self.store.put(&self.profile, &before, &after),
            )?;
            *self.session.borrow_mut() = Some(after);
            Ok(())
        });
    }

    /// A new session from the stored password, for a command that nobody has to watch.
    /// With `auto_login` off it sends nothing.
    fn sign_in_again(&self) -> Result<(), CliError> {
        let login = format!("run `{BIN} auth login --profile {}`", self.name());
        if !self.cfg.auto_login() {
            return Err(CliError::Auth(
                "portal session expired (auto_login is off); nothing was sent".into(),
            )
            .with_remedy(login));
        }
        let username = self.username()?;
        let used = self.session()?;
        self.store.lock.hold(|| {
            let mut latest = self.latest()?;
            self.check_owner(&latest)?;
            if latest.session.is_some() && latest.session != used {
                // Another command signed in while this one waited.
                *self.session.borrow_mut() = Some(latest);
                return Ok(());
            }
            if latest.password.is_some()
                && latest.beside.guard.blocked(now()).is_none()
                && !self.quiet
            {
                // Announced rather than silent: the password leaving the keychain is
                // worth one line of stderr.
                eprintln!("session expired — re-authenticating as {username}");
            }
            self.send(&mut latest, Sender::Run)
        })
    }

    /// Send the stored password, once, and store what came of it and the session it
    /// got. The lock is held and `latest` was read under it. Every password goes
    /// through here.
    pub fn send(&self, latest: &mut Credentials, sender: Sender<'_>) -> Result<(), CliError> {
        let username = self.username()?;
        if latest.password.is_none() {
            return Err(CliError::Auth("no password is stored".into())
                .because(Reason::NoCredential)
                .with_remedy(format!("run `{BIN} auth login --profile <NAME>`")));
        }
        let portal = self.portal()?;
        send_password(
            latest,
            |l| &mut l.beside.guard,
            now(),
            sender,
            |l| self.put(l),
            |block| self.blocked(block),
            |l| {
                let password = l.password.as_ref().map_or("", Sensitive::expose);
                portal.login(username, &pk_cli_secrets::Secret::new(password))?;
                // A post the portal took is a sign-in only once a read proves the session:
                // one that does not would have every later command post the password again.
                prove(&portal)
            },
        )?;
        latest.beside.username = Some(username.to_string());
        self.put(latest)?;
        self.signed_in(&portal, latest)
    }

    /// Store the session `portal` got, which a read proved. The lock is held.
    fn signed_in(&self, portal: &Portal, latest: &mut Credentials) -> Result<(), CliError> {
        let session = portal.session_bundle().ok_or_else(|| {
            CliError::Upstream("login succeeded but the portal issued no session cookie".into())
        })?;
        latest.session = Some(Sensitive::new(session.expose()));
        self.put(latest)
    }

    /// The error of a command that sends nothing, since of what came of an earlier try.
    pub fn blocked(&self, block: &PasswordBlock) -> CliError {
        let name = self.name();
        CliError::Auth(format!(
            "the password stored for profile `{name}` was sent on {}, and the portal {}; it was \
             not sent again, since failed sign-ins can lock the account",
            block.at,
            block.why.said()
        ))
        .because(block.why.reason())
        .with_remedy(self.way_on(block))
    }

    /// What a person can do about `block`.
    fn way_on(&self, block: &PasswordBlock) -> String {
        let name = self.name();
        let new = format!("`{BIN} auth login --overwrite --profile {name}`");
        let retry = format!("`{BIN} auth retry --profile {name}`");
        // The release before profiles writes the password this profile reads, and knows
        // nothing of the record.
        let changed = match adopted(&self.profile) {
            true => format!(
                ". If a release before 0.4.0 stored another password since, {retry} sends that one"
            ),
            false => String::new(),
        };
        match (block.why, &block.again_at) {
            (Why::OutcomeUnknown, Some(_)) => {
                format!("a command after that sends it once more by itself, and {retry} now")
            }
            (Why::OutcomeUnknown, None) => {
                format!("{retry} sends it once more; with another password, {new}")
            }
            (Why::Refused, _) => format!("with the account's current password, {new}{changed}"),
            (Why::Locked, _) => format!(
                "unlock the account at the portal first; then {retry}, or with another password \
                 {new}"
            ),
            (Why::NeedsPerson, _) => {
                format!("sign in at the portal and set a new password; then store it with {new}")
            }
        }
    }
}

/// The proof that a post the portal took gave a session: a session cookie, and a read of
/// the payment history that the portal does not send back to sign-in. Only that bounce,
/// or no cookie, leaves what came of the password unknown. A read that fails otherwise
/// (no connection, a 5xx) says nothing of it: the session is kept, nothing is recorded,
/// and the next read decides.
fn prove(portal: &Portal) -> Result<(), pk_cli_auth::password_guard::Unsigned> {
    use pk_cli_auth::password_guard::Unsigned;
    let why = Why::OutcomeUnknown;
    let unknown = |e: CliError| {
        let e = CliError::Auth(format!(
            "the portal took the password, but the session it gave did not open the payment \
             history: {}",
            e.message()
        ));
        Unsigned::because(why, e.because(why.reason()))
    };
    if let Err(e) = portal.get_text(HISTORY_PAGE) {
        if e.is_auth() {
            return Err(unknown(e));
        }
    }
    match portal.session_bundle() {
        Some(_) => Ok(()),
        None => Err(unknown(CliError::Upstream(
            "the portal issued no session cookie".into(),
        ))),
    }
}

/// `e` with the profile's name where a message has `<NAME>`: what the handshake and the
/// reads say is written without knowing the profile.
pub fn named(e: CliError, profile: &ProfileName) -> CliError {
    let fill = |s: &str| s.replace("<NAME>", profile.as_str());
    let (reason, remedy) = (e.reason(), e.remedy().map(fill));
    let mut named = match e.into_base() {
        CliError::Usage(m) => CliError::Usage(fill(&m)),
        CliError::Auth(m) => CliError::Auth(fill(&m)),
        CliError::NotFound(m) => CliError::NotFound(fill(&m)),
        CliError::Upstream(m) => CliError::Upstream(fill(&m)),
        CliError::ConfirmationRequired(m) => CliError::ConfirmationRequired(fill(&m)),
        CliError::Keychain(m) => CliError::Keychain(fill(&m)),
        CliError::Other(m) => CliError::Other(fill(&m)),
        other => other,
    };
    if let Some(reason) = reason {
        named = named.because(reason);
    }
    match remedy {
        Some(remedy) => named.with_remedy(remedy),
        None => named,
    }
}
