//! `wabhoa` — piekstra-family CLI for the Western Alliance Bank community
//! association (HOA) assessment payment portal.
//!
//! Conforms to piekstra-cli/1. Read-only today: every command observes, none
//! mutate. The portal's write surface — payments, schedules, saved payment
//! methods, profile edits — is catalogued in `src/writes.rs` and printed by
//! `wabhoa writes`, deliberately unimplemented.

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use pk_cli_auth::password_guard::RetryArgs;
use pk_cli_auth::reset::{Reset, ResetArgs};
use pk_cli_auth::{KeyArgs, LoginArgs, LogoutArgs, SetCredentialArgs};
use pk_cli_config::profile::command::ProfilesCommand;
use pk_cli_config::profile::ProfileArg;
use pk_cli_config::ConfigStore;
use pk_cli_core::info::{AuthInfo, CliInfo};
use pk_cli_core::transport::require_secure_url;
use pk_cli_core::{output, CliError, CommonArgs};
use pk_cli_selfupdate::{SelfUpdateArgs, Updater};

use wabhoa::account::{named, Account};
use wabhoa::auth;
use wabhoa::commands::{
    api, documents, methods, notifications, payments, profile, properties, scheduled, summary,
    writes, Ctx,
};
use wabhoa::config::{self, Config, Settings};
use wabhoa::credentials::Store;
use wabhoa::profiles::Host;
use wabhoa::BIN;

const REPO: &str = "property-toolbelt/westernalliancebank-hoa-cli";

/// Western Alliance Bank HOA assessment portal from the command line —
/// properties, balances, payment history, and schedules. Read-only. Unofficial.
///
/// Each portal login is a profile, and every command that reads an account names
/// one with `--profile <NAME>`.
#[derive(Parser, Debug)]
#[command(name = BIN, version, about, long_about = None)]
struct Cli {
    #[command(flatten)]
    common: CommonArgs,

    #[command(flatten)]
    profile: ProfileArg,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Portal login, session status, and credential management.
    #[command(subcommand)]
    Auth(AuthCmd),
    /// The profiles, one for each portal login: list, add, rename, remove, adopt,
    /// leftovers. `--profile` picks one for a command.
    #[command(subcommand)]
    Profiles(ProfilesCommand),
    /// Non-secret settings.
    #[command(subcommand)]
    Config(ConfigCmd),
    /// Everything at a glance: balances, schedules, recent payments.
    Summary,
    /// Properties this login pays assessments for.
    #[command(subcommand)]
    Properties(properties::Cmd),
    /// Assessment payment history.
    #[command(subcommand)]
    Payments(payments::Cmd),
    /// Recurring payments the portal makes automatically.
    #[command(subcommand)]
    Scheduled(scheduled::Cmd),
    /// Saved payment methods, as the portal masks them.
    #[command(subcommand)]
    Methods(methods::Cmd),
    /// Payment notices the portal emailed out.
    #[command(subcommand)]
    Notifications(notifications::Cmd),
    /// Published documents — association statement packets (documents/v1).
    #[command(subcommand, visible_alias = "statements")]
    Documents(documents::Cmd),
    /// The account holder on file (not a login: `--profile` picks one of those).
    Profile,
    /// Portal write endpoints this CLI deliberately does not implement.
    Writes,
    /// Raw portal API passthrough.
    Api(api::ApiArgs),
    /// Update to the latest release from GitHub.
    SelfUpdate(SelfUpdateArgs),
    /// Print a shell completion script.
    Completions { shell: Shell },
    /// Machine-readable capability discovery (cli-info/v1).
    Info,
}

#[derive(Subcommand, Debug)]
enum AuthCmd {
    /// Log in to the portal and cache the session.
    Login(LoginArgs),
    /// Report credential and session state (auth-status/v1).
    Status,
    /// Send the stored password once more, after a try that did not sign in stopped
    /// every command from doing so (auth-retry/v1). Asks first. With nothing to retry it
    /// sends nothing, and `signed_in` says only that a session is stored.
    Retry(RetryArgs),
    /// Clear the cached session; --forget also removes the stored password of this
    /// profile.
    Logout(LogoutArgs),
    /// Store the password without sending it (rotation / headless setup); the next read
    /// is its first try.
    SetCredential(SetCredentialArgs),
    /// Read every keychain item this profile's commands can need, and say what the
    /// keychain did (auth-key/v1). Run it at the screen after an update and answer each
    /// dialog with Always Allow, so that none is left for a run nobody watches.
    Key(KeyArgs),
    /// Remove every entry of the vault and its key, of every profile, and the keychain
    /// items from before profiles (auth-reset/v1): for a key that is lost.
    Reset(ResetArgs),
}

#[derive(Subcommand, Debug)]
enum ConfigCmd {
    /// Print the resolved config file path.
    Path,
    /// Show the effective configuration.
    Show,
    /// Set a config key: base_url or auto_login for every profile, or username for the
    /// one of --profile.
    Set { key: String, value: String },
    /// Remove a config key.
    Unset { key: String },
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(&cli) {
        std::process::exit(output::fail(&e, cli.common.json));
    }
}

fn run(cli: &Cli) -> Result<(), CliError> {
    let config = ConfigStore::new(BIN);
    let common = &cli.common;
    if let (Some(_), Some(command)) = (&cli.profile.profile, profile_free(&cli.command)) {
        return Err(CliError::Usage(format!(
            "`{BIN} {command}` acts on no profile, so it takes no --profile"
        )));
    }
    let read = |command: &dyn Fn(&Ctx) -> Result<(), CliError>| as_profile(cli, &config, command);
    match &cli.command {
        Command::Auth(AuthCmd::Reset(args)) => reset(common, args, &config),
        Command::Auth(cmd) => read(&|ctx| auth_cmd(ctx, cmd)),
        Command::Profiles(cmd) => pk_cli_config::profile::command::run(
            cmd,
            &Host {
                config: &config,
                store: &Store::open()?,
            },
            common,
        ),
        Command::Config(cmd) => config_cmd(cli, cmd, &config),
        Command::Summary => read(&summary::run),
        Command::Properties(cmd) => read(&|ctx| properties::run(ctx, cmd)),
        Command::Payments(cmd) => read(&|ctx| payments::run(ctx, cmd)),
        Command::Scheduled(cmd) => read(&|ctx| scheduled::run(ctx, cmd)),
        Command::Methods(cmd) => read(&|ctx| methods::run(ctx, cmd)),
        Command::Notifications(cmd) => read(&|ctx| notifications::run(ctx, cmd)),
        Command::Documents(cmd) => read(&|ctx| documents::run(ctx, cmd)),
        Command::Profile => read(&profile::run),
        Command::Writes => writes::run(common),
        Command::Api(args) => read(&|ctx| api::run(ctx, args)),
        Command::SelfUpdate(args) => Updater {
            repo: REPO.into(),
            binary: BIN.into(),
            target: env!("BUILD_TARGET").into(),
            current: env!("CARGO_PKG_VERSION").into(),
        }
        .run(args, common.json, common.quiet),
        Command::Completions { shell } => {
            clap_complete::generate(*shell, &mut Cli::command(), BIN, &mut std::io::stdout());
            Ok(())
        }
        Command::Info => {
            let info = CliInfo::new(
                BIN,
                env!("CARGO_PKG_VERSION"),
                &format!("https://github.com/{REPO}"),
                AuthInfo {
                    required: true,
                    method: "password".into(),
                    login_hint: Some(format!("{BIN} auth login --profile <NAME>")),
                },
                &[
                    "profiles",
                    "summary",
                    "properties",
                    "payments",
                    "scheduled",
                    "methods",
                    "notifications",
                    "documents",
                    "profile",
                    "writes",
                    "api",
                ],
            )
            .with_profiles(&[pk_cli_documents::PROFILE]);
            output::json(&serde_json::to_value(&info).unwrap());
            Ok(())
        }
    }
}

/// The command, when it acts on no profile and so refuses `--profile`. `config set|unset`
/// of a shared key refuses it in [`change`].
fn profile_free(command: &Command) -> Option<&'static str> {
    match command {
        Command::Profiles(_) => Some("profiles"),
        Command::Writes => Some("writes"),
        Command::SelfUpdate(_) => Some("self-update"),
        Command::Completions { .. } => Some("completions"),
        Command::Info => Some("info"),
        Command::Auth(AuthCmd::Reset(_)) => Some("auth reset"),
        Command::Config(ConfigCmd::Path) => Some("config path"),
        Command::Config(ConfigCmd::Show) => Some("config show"),
        _ => None,
    }
}

/// Run `command` for the account of `--profile`, which must be given and configured: the
/// first thing of every command that touches an account, before the keychain is read.
fn as_profile(
    cli: &Cli,
    config: &ConfigStore,
    command: &dyn Fn(&Ctx) -> Result<(), CliError>,
) -> Result<(), CliError> {
    let cfg: Config = config.load()?;
    let name = cli.profile.require(&cfg.profiles, BIN)?;
    let store = Store::open()?;
    let account = Account::new(
        &store,
        config,
        &cfg,
        cfg.profiles.stored(&name)?,
        cli.common.quiet,
    )?;
    command(&Ctx {
        common: &cli.common,
        account: &account,
    })
    .map_err(|e| named(e, &name))
}

fn auth_cmd(ctx: &Ctx, cmd: &AuthCmd) -> Result<(), CliError> {
    let (common, account) = (ctx.common, ctx.account);
    match cmd {
        AuthCmd::Login(args) => auth::login(common, args, account),
        AuthCmd::Status => auth::status(common, account),
        AuthCmd::Retry(args) => auth::retry(common, args, account),
        AuthCmd::Logout(args) => auth::logout(common, args, account),
        AuthCmd::SetCredential(args) => auth::set_credential(common, args, account),
        AuthCmd::Key(args) => {
            let keys = account.store.check_keys(&account.profile, args)?;
            match keys.emit(common.json) {
                0 => Ok(()),
                // The document is out; an error returned would print another.
                code => std::process::exit(code),
            }
        }
        AuthCmd::Reset(_) => unreachable!("needs no profile"),
    }
}

/// `auth reset`: for a vault whose key is lost, so no profile is asked for.
fn reset(common: &CommonArgs, args: &ResetArgs, config: &ConfigStore) -> Result<(), CliError> {
    let store = Store::open()?;
    let profiles = || Ok(config.load::<Config>()?.profiles);
    let items = || store.delete_items();
    Reset::new(BIN, "Western Alliance Bank HOA", &store.vault, &store.lock)
        .profiles(&profiles)
        .also(
            "the keychain items of the sign-in from before profiles: store its password again \
             with `wabhoa auth login --overwrite --profile <NAME>`",
            &items,
        )
        .run(args, common)
}

fn config_cmd(cli: &Cli, cmd: &ConfigCmd, store: &ConfigStore) -> Result<(), CliError> {
    match cmd {
        ConfigCmd::Path => {
            println!("{}", store.path()?.display());
            Ok(())
        }
        ConfigCmd::Show => {
            let cfg: Config = store.load()?;
            let v = serde_json::to_value(&cfg).unwrap_or_default();
            if cli.common.json {
                output::json(&v);
            } else {
                output::render(&v);
            }
            Ok(())
        }
        ConfigCmd::Set { key, value } => change(cli, store, key, Some(value)),
        ConfigCmd::Unset { key } => change(cli, store, key, None),
    }
}

/// `config set` and `config unset`: one locked read, change and write.
fn change(
    cli: &Cli,
    store: &ConfigStore,
    key: &str,
    value: Option<&String>,
) -> Result<(), CliError> {
    let text = || value.cloned();
    let flag = || value.map(|v| parse_bool(v)).transpose();
    if key != "username" && cli.profile.profile.is_some() {
        return Err(CliError::Usage(format!(
            "`{key}` is shared by every profile, so it takes no --profile"
        )));
    }
    if let (Some(url), "base_url") = (value, key) {
        require_secure_url(url)?;
    }
    if key == "username" {
        // A sign-in from before profiles says whose it is only by the name that changes.
        as_profile(cli, store, &|ctx| ctx.account.record_owner())?;
    }
    store.update(|cfg: &mut Config| {
        match key {
            "base_url" => cfg.base_url = text(),
            "auto_login" => cfg.auto_login = flag()?,
            "username" => {
                let name = cli.profile.require(&cfg.profiles, BIN)?;
                let adopted = cfg.profiles.legacy_credential(&name).is_some();
                let settings = Settings { username: text() };
                cfg.profiles.set_settings(&name, &settings)?;
                // The release before profiles reads the same password with this name.
                if adopted {
                    cfg.username = text();
                }
            }
            other => return Err(unknown_key(other)),
        }
        Ok(())
    })
}

/// Parse a boolean config value, accepting the spellings a user actually
/// types rather than only Rust's.
fn parse_bool(v: &str) -> Result<bool, CliError> {
    match v.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Ok(true),
        "false" | "no" | "off" | "0" => Ok(false),
        other => Err(CliError::Usage(format!(
            "expected a boolean (true/false), got `{other}`"
        ))),
    }
}

fn unknown_key(key: &str) -> CliError {
    CliError::Usage(format!(
        "unknown config key `{key}` (known: {})",
        config::KNOWN_KEYS.join(", ")
    ))
}
