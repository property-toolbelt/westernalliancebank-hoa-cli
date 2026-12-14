# wabhoa — Western Alliance Bank HOA payment portal CLI

[![CI](https://github.com/property-toolbelt/westernalliancebank-hoa-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/property-toolbelt/westernalliancebank-hoa-cli/actions/workflows/ci.yml)
[![release](https://img.shields.io/github/v/release/property-toolbelt/westernalliancebank-hoa-cli?sort=semver)](https://github.com/property-toolbelt/westernalliancebank-hoa-cli/releases)
[![license](https://img.shields.io/badge/license-AGPL--3.0--only-blue)](#license)

Read your HOA assessment account from the command line: properties and
balances, payment history, recurring schedules, saved payment methods, and the
notices the portal emails you — from the Western Alliance Bank community
association payment portal your management company uses. Fast, keychain-secured,
agent-friendly.

**Every command is a read.** Nothing in this CLI moves money, changes a payment
schedule, or edits a saved account. Run `wabhoa writes` to see exactly what the
portal *can* do that this CLI deliberately doesn't.

> Unofficial and not affiliated with Western Alliance Bank. It drives the
> portal's own undocumented endpoints, which can change without notice. See
> [`docs/api.md`](docs/api.md).

## Install

```console
# from source (recent stable Rust; MSRV 1.89)
$ cargo install --git https://github.com/property-toolbelt/westernalliancebank-hoa-cli --locked
$ make install        # cargo install --locked --path . --force
```

Prebuilt tarballs ship with each release; `wabhoa self-update` pulls the latest.

## Quick start

Each portal login is a **profile**. Every command that reads an account names one
with `--profile <NAME>`; no variable or setting picks one.

```console
$ wabhoa profiles add home
$ wabhoa config set username you@example.com --profile home
$ wabhoa auth login --profile home         # prompts for your portal password
$ wabhoa summary --profile home
```

`auth login` stores the password in the OS keychain, encrypted under a key kept
there, and keeps the portal session beside it. Later commands reuse the session.

**Upgrading from 0.3.x:** run `wabhoa profiles adopt <NAME>` once. The password
and the session stay in their keychain items and the username in `config.json`,
where 0.3.x finds them. Then run `wabhoa auth key --profile <NAME>` at the screen
and answer each keychain dialog with Always Allow, so that no run nobody watches
meets one. `$WABHOA_USERNAME` is no longer read. The [CHANGELOG](CHANGELOG.md) has
the way back.

**The portal expires sessions within a day.** Rather than making you re-run
`auth login` most mornings, commands sign in again with the stored password,
once in the run, and retry — announced on stderr, never silently:

```console
$ wabhoa summary --profile home
session expired — re-authenticating as you@example.com
Properties:
...
```

Turn it off with `wabhoa config set auto_login false`: an expired session then
sends nothing and exits 3 with the login command. Two commands that find the
session expired at once send the password once.

**A password the portal did not take is not sent again.** What came of each try
is kept beside the password. After the portal refuses it, says the account is
locked, or asks for a new password, every later command stops before it sends
anything (exit 3; `password_refused`, `account_locked` or `password_needs_person`
as the JSON error's `reason`), since each failed sign-in counts toward the
account's lock. A try with no answer allows one more after 15 minutes. A taken
password whose new session the portal sends straight back to sign-in counts as no
answer; a check after it that fails any other way (no connection, a 5xx) keeps the
session and records nothing. Then:

```console
$ wabhoa auth status --profile home                 # shows password_block
$ wabhoa auth login --overwrite --profile home      # another password
$ wabhoa auth retry --profile home                  # the same one, once more (asks first)
```

A keychain read without a terminal ends after 60 seconds with exit 3
(`key_not_read`): answer the dialog, or run `wabhoa auth key --profile <NAME>` at
the screen; do not run the command again at once, since each run raises another
dialog. `WABHOA_KEYCHAIN_WAIT` sets another wait in seconds.

To load the password from a password manager instead of typing it (this sends
nothing; the next read is its first try):

```console
$ op read 'op://Private/pay.westernalliancebank.com/password' \
    | wabhoa auth set-credential --stdin --overwrite --profile home
```

There is no two-factor step — the portal doesn't have one.

### Other banks on the same platform

The portal is white-labeled. Alliance Association Bank runs the same
application, so pointing `base_url` at it is expected to work:

```console
$ wabhoa config set base_url https://pay.allianceassociationbank.com
```

## Commands

Every command below that reads an account takes `--profile <NAME>`:

```console
wabhoa profiles list | add | rename | remove | adopt | leftovers
wabhoa summary --profile <NAME>       # balances, schedules, recent payments
wabhoa properties list                # properties, with association + account IDs
wabhoa properties get <id>            # one property, incl. published balance
wabhoa payments list                  # payment history, newest first
wabhoa payments list --start 2026-01-01 --end 2026-06-30
wabhoa payments list --status Processed --limit 100
wabhoa payments get <transaction#>    # one payment in full
wabhoa scheduled list                 # recurring payments the portal will make
wabhoa methods list                   # saved bank accounts/cards, masked
wabhoa notifications list             # payment notices sent to you
wabhoa notifications get <id>         # one notice, with its message body
wabhoa documents list                 # statement packets, if published (alias: statements)
wabhoa documents download <id> -o PATH    # one statement's PDF
wabhoa documents download --all -o DIR    # every published statement
wabhoa profile                        # the account holder on file
wabhoa api <path> [--data JSON] [--raw]   # raw passthrough
wabhoa auth login | status | retry | logout | set-credential | key --profile <NAME>
wabhoa auth reset                     # for a lost vault key: every profile's sign-in goes
wabhoa writes                         # portal writes this CLI does NOT do (no profile)
wabhoa config path | show | set <k> <v> | unset <k>
wabhoa self-update [--check] [-y]
wabhoa completions <shell>
wabhoa info                           # machine-readable discovery (cli-info/v1)
```

Every command takes `--json`. `list` subcommands alias to `ls`.

## Examples

```console
$ wabhoa summary --profile home
Properties:
ADDRESS | ASSOCIATION_ID | ACCOUNT_NUMBER | BALANCE_PUBLISHED
1 Sample St | SA | 222222 | false

Scheduled payments:
PROPERTY | NEXT_PAYMENT_DATE | FREQUENCY | AMOUNT
1 Sample St | 2026-09-01 | Monthly | 100.0

Recent payments:
PAYMENT_DATE | PROPERTY | AMOUNT | STATUS
2026-08-01 | 1 Sample St | 100.0 | Processed
2026-07-01 | 1 Sample St | 100.0 | Processed
```

```console
$ wabhoa payments list --limit 2 --profile home
PAYMENT_DATE | PROPERTY | AMOUNT | STATUS | TYPE | TRANSACTION_NUMBER
2026-08-01 | 1 Sample St | 100.0 | Processed | ECheck | 10000001
2026-07-01 | 1 Sample St | 100.0 | Processed | ECheck | 10000002
```

```console
$ wabhoa --json --profile home payments get 10000001
{
  "schema": "payment/v1",
  "transaction_number": "10000001",
  "payment_date": "2026-08-01",
  "processed_date": "2026-08-02",
  "status": "Processed",
  "type": "ECheck",
  "property": "1 Sample St",
  "payment_method": "SAMPLE BANK, NA X-0000",
  "amount": 100.0,
  "fee": 0.0,
  "total": 100.0
}
```

### Statement downloads (the `documents/v1` profile)

Statement packets are exposed under the shared **`documents/v1`** surface —
`documents list` / `documents download` — so any tool that knows the profile
drives wabhoa the same way it drives the other family CLIs. The old spelling
`statements` stays as an alias.

```console
$ wabhoa documents list --profile home
DATE       | NAME                   | AMOUNT | ID
2026-01-15 | January 2026 Statement | 100.0  | 9001_SA_222222_2026-01_statement.pdf

$ wabhoa documents download 9001_SA_222222_2026-01_statement.pdf --profile home
Saved January 2026 Statement → 2026-01-15 January_2026_Statement.pdf (12345 bytes)

$ wabhoa documents download --all -o ~/Documents/hoa-statements/ --profile home
```

`-o PATH` writes to a file (or a directory, which gets the derived name
appended); `-o -` streams the PDF to stdout for piping. `--all` fetches every
statement the portal lists into the given directory (or the current one). The
`--json` shapes are `document-list/v1` (list), `document-download/v1` (a single
fetch), and `document-download-batch/v1` (`--all`); the statement's `amount`
rides along as a provider-extra field. Since `-o -` and `--json` would both
claim stdout, asking for both is a usage error rather than a corrupt stream.

A file is written only after the downloaded bytes are confirmed to be a PDF.
The portal reports failures with an HTTP `200` and can hand back an HTML error
or login page in the same base64 field a real statement arrives in, so a
missing `%PDF-` header is treated as an upstream failure (exit 5) with nothing
written — rather than saving a login page under a `.pdf` name and reporting
success.

Many associations publish nothing here, in which case `list` is empty and
`download --all` reports zero. That is a portal-side fact, not a bug.

### About balances

Many associations don't publish a balance through this portal. When that's the
case the portal reports `0`, which reads as "paid up" but means "not published".
`wabhoa` reports `balance_published: false` and **omits** the balance instead:

```console
$ wabhoa properties get 1111111 --profile home
...
balance_published: false
```

If your association does publish one, `balance` and `next_assessment_date`
appear alongside it.

## Configuration

`~/.config/wabhoa/config.json`, via `wabhoa config`:

| Key | Default | Meaning |
| --- | --- | --- |
| `username` | — | The profile's portal login email, with `--profile` (`config set username <EMAIL> --profile <NAME>`). |
| `base_url` | `https://pay.westernalliancebank.com` | Shared by every profile. For the other banks on this platform. Must be `https`; plain `http` works only to this machine, and anything else is refused with exit 2. Set it to the host that answers the login: the login refuses a redirect to another host, with exit 5. |
| `auto_login` | `true` | Shared. Sign in again with the stored password when the portal expires the session. A password the portal refused is never sent again either way. |

The profiles are in the same file, under `profiles`. Secrets never land here:
each profile's password and session are in the vault, encrypted under a key in
the OS keychain (service `piekstra.wabhoa`); the adopted profile keeps them in the
items `password` and `session` of that service, where 0.3.x reads them. A
top-level `username` is the adopted profile's.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Keychain or unclassified failure |
| 2 | Usage error, including no, an unknown or a malformed `--profile` |
| 3 | Auth required or session expired — run `wabhoa auth login --profile <NAME>`; a stored password not sent again; a keychain read not answered |
| 4 | Not found |
| 5 | Portal/network failure; the config lock held for 10 s |
| 6 | Refused: a write was requested of a read-only CLI |

## Development

```console
$ make verify     # fmt-check + clippy -D warnings + tests + smoke — the CI gate
$ make test       # unit + integration with the feature `test-keys`; offline, the keychain in files
$ make dev        # debug build, re-signed so keychain grants survive rebuilds
```

Tests run the real parsers over scrubbed captures of real portal responses; see
[`tests/fixtures/README.md`](tests/fixtures/README.md) before touching one.
[`AGENTS.md`](AGENTS.md) has the conventions and the portal's gotchas.

## License

Copyright (C) 2026 Caleb Piekstra. Licensed under the GNU Affero General Public
License, version 3 only (AGPL-3.0-only); see [LICENSE](LICENSE). Releases up to
and including v0.3.3 were published under MIT OR Apache-2.0.
