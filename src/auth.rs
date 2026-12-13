//! `wabhoa auth`: signing a profile in and out, and what is known of its sign-in. Every
//! password goes out through `Account::send`.

use pk_cli_auth::password_guard::{RetryArgs, RetryDone, Sender};
use pk_cli_auth::{AuthMethod, AuthStatus, LoginArgs, LogoutArgs, SetCredentialArgs};
use pk_cli_core::{confirm, output, CliError, CommonArgs};

use crate::account::Account;
use crate::credentials::{Credentials, Sensitive};

fn say(common: &CommonArgs, text: impl FnOnce() -> String) {
    if !common.quiet {
        eprintln!("{}", text());
    }
}

/// `auth login`: with a password given, it is stored with the try it gets, so a refused
/// one is on record and not sent again. Without one, the stored one is tried, unless an
/// earlier try stopped it. The portal has no second factor.
pub fn login(common: &CommonArgs, args: &LoginArgs, account: &Account) -> Result<(), CliError> {
    // The password goes to this host, so refuse it before asking for the password.
    account.portal()?;
    let username = account.username()?;
    let source = &args.source;
    // A supplied password is read first, so a bad source flag costs no keychain read.
    let mut password = match source.stdin || source.from_env.is_some() {
        true => Some(source.read(None)?),
        false => None,
    };
    account.store.before_signin(&account.profile)?;
    let stored = account.stored()?;
    if password.is_none() && (args.overwrite || stored.password.is_none()) {
        let prompt = (!args.non_interactive).then_some("Portal password");
        password = Some(source.read(prompt)?);
    }
    if password.is_some() && stored.password.is_some() && !args.overwrite {
        return Err(CliError::Usage(format!(
            "a password is already stored for profile `{}` — pass --overwrite to replace it",
            account.name()
        )));
    }
    let sent = account.store.lock.hold(|| {
        let mut latest = account.latest()?;
        match &password {
            Some(new) => latest.new_password(username, Sensitive::new(new.expose()))?,
            None => account.check_owner(&latest)?,
        }
        if args.no_verify {
            account.put(&latest)?;
            return Ok(false);
        }
        if let Some(block) = latest.beside.guard.record() {
            return Err(account.blocked(block));
        }
        account.send(&mut latest, Sender::Run).map(|()| true)
    })?;
    say(common, || match sent {
        true => format!("signed in; session stored for profile `{}`", account.name()),
        false => format!(
            "password stored for {username}; nothing was sent (--no-verify): the next read is \
             its first try"
        ),
    });
    Ok(())
}

/// `auth retry`: a person has the stored password sent once more, after a try that
/// stops every command from doing so.
pub fn retry(common: &CommonArgs, args: &RetryArgs, account: &Account) -> Result<(), CliError> {
    let name = account.name();
    // First: with nothing on record this sends nothing, and needs no confirmation.
    let stored = account.stored()?;
    let Some(block) = stored.beside.guard.record().cloned() else {
        let done = RetryDone::nothing(stored.session.is_some(), None);
        return said(common, &done, || {
            format!("nothing to retry: no failed try holds back the password of profile `{name}`")
        });
    };
    confirm::require_confirmable(
        args.force,
        common.interactive(),
        "send the stored password once more",
    )?;
    confirm::confirm(
        args.force,
        &format!(
            "The password was sent on {} and the portal {}. Send it once more? Failed sign-ins \
             can lock the account",
            block.at,
            block.why.said()
        ),
    )?;
    account.store.lock.hold(|| {
        let mut latest = account.latest()?;
        account.check_owner(&latest)?;
        account.send(&mut latest, Sender::Person(&block))
    })?;
    said(common, &RetryDone::new(None), || {
        format!("signed in; session stored for profile `{name}`")
    })
}

/// `auth-retry/v1`.
fn said(
    common: &CommonArgs,
    done: &RetryDone,
    text: impl FnOnce() -> String,
) -> Result<(), CliError> {
    if common.json {
        let v = serde_json::to_value(done)
            .map_err(|e| CliError::Other(format!("encoding the answer: {e}")))?;
        output::json(&v);
    } else if !common.quiet {
        eprintln!("{}", text());
    }
    Ok(())
}

/// `auth logout`. With `--forget` all that is kept for the profile goes, by name, so a
/// lost key is no obstacle. The profile stays listed, and no other profile's settings
/// or the shared ones change.
pub fn logout(common: &CommonArgs, args: &LogoutArgs, account: &Account) -> Result<(), CliError> {
    let text = if args.forget {
        account
            .store
            .lock
            .forget(|| account.store.delete(&account.profile))?;
        account.store.vault.clear_if_empty()?;
        "session cleared; password removed"
    } else {
        account.update(|c| {
            c.session = None;
            Ok(())
        })?;
        "session cleared (password kept; use --forget to remove it)"
    };
    say(common, || text.into());
    Ok(())
}

/// `auth set-credential`: a password stored as it is given. It sends nothing; the next
/// read is its first try. Stored in the same order of writes as a sign-in: the item
/// first, the cleared record last.
pub fn set_credential(
    common: &CommonArgs,
    args: &SetCredentialArgs,
    account: &Account,
) -> Result<(), CliError> {
    let secret = args.source.read(None)?;
    let username = account.username()?;
    account.store.before_signin(&account.profile)?;
    account.update(|c| {
        if c.password.is_some() && !args.overwrite {
            return Err(CliError::Usage(
                "a password is already stored; pass --overwrite to replace it".into(),
            ));
        }
        c.new_password(username, Sensitive::new(secret.expose()))
    })?;
    say(common, || {
        format!(
            "password stored for profile `{}`; nothing was sent: the next read is its first try",
            account.name()
        )
    });
    Ok(())
}

/// `auth status`: what is stored, with no request. A stored session is necessary but
/// not sufficient; the first read is the real check.
pub fn status(common: &CommonArgs, account: &Account) -> Result<(), CliError> {
    let stored: Credentials = account.stored()?;
    let mismatch = account.check_owner(&stored).err();
    let has_session = stored.session.is_some() && mismatch.is_none();
    let mut st = AuthStatus::new(true, has_session, AuthMethod::Password);
    st.username = account.configured_username().map(str::to_string);
    st.credential_in_keychain = Some(stored.password.is_some());
    let record = stored.beside.guard.record();
    if common.json {
        let mut v = st.to_json();
        v["profile"] = serde_json::json!(account.name().as_str());
        if let Some(block) = record {
            v["password_block"] = serde_json::to_value(block.status())
                .map_err(|e| CliError::Other(format!("encoding the status: {e}")))?;
        }
        if let Some(e) = &mismatch {
            v["mismatch"] = e.to_json()["error"].clone();
        }
        output::json(&v);
    } else {
        st.render();
    }
    if !common.quiet {
        if let Some(block) = record {
            eprintln!("{}", account.blocked(block));
        }
        if let Some(e) = &mismatch {
            eprintln!("{e}");
        }
    }
    Ok(())
}
