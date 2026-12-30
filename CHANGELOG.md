# Changelog

## v0.4.2 — unreleased

- Built on cli-common v0.60.0: `self-update` re-signs with the Apple Development identity when
  the keychain has one, else `pk-cli-codesign`, and keeps the code identifier `wabhoa`. It used
  to put every update back on `pk-cli-codesign`, so each update raised the keychain dialog again.

## v0.4.1 — 2026-12-14

- After a login the portal took, only a read it sends back to sign-in leaves what came of the
  password unknown. A check that fails otherwise (no connection, a 5xx) no longer records
  `password_outcome_unknown`, which held the password back for 15 minutes: the session is kept, and
  the next read decides.
- A `401`'s message counts as a lock only for the word "lock" or "locked" on its own. "Blocked",
  "unlocked" or "clock" in it was read as a lock and named the wrong remedy (unlock the account);
  it is a refusal now.

## v0.4.0

**Breaking**

- **Every command that touches the account needs `--profile <NAME>`**; `info`, `writes`,
  `profiles`, `config` (but `username`), `completions`, `self-update` and `auth reset` do
  not. There is no default, also with one profile. Without it a command is exit 2, reason
  `profile_required`, and lists the names.
- **Run `wabhoa profiles adopt <NAME>` once**, then `wabhoa auth key --profile <NAME>` at
  the screen and answer each keychain dialog with Always Allow. The password and the session
  stay in their keychain items (`piekstra.wabhoa` / `password`, `session`) and the username at
  the top of `config.json`, where 0.3.x finds them.
- **Callers that pass no `--profile` stop with exit 2 until they do**: the claude-plugins
  `organize-scans` skill and command (`documents download`, `documents list --json`, `auth
  login`), and cli-mcp's `wabhoa_cli` when the model gives no profile. Give them theirs before
  this release replaces 0.3.3 where they run.
- Profile-free commands refuse `--profile` with exit 2: `profiles`, `writes`, `info`,
  `completions`, `self-update`, `config path|show`, `auth reset`, and `config set|unset` of
  `base_url` and `auto_login`.
- `$WABHOA_USERNAME` is no longer read: `wabhoa config set username <EMAIL> --profile <NAME>`.
- `auth logout --forget` removes that profile's password, session and record, and keeps the
  config file, which holds the profiles and the shared settings. It used to delete the config.
- `auth set-credential` needs the profile's `username` first, sends nothing, and ends the
  stored session: the next read is the new password's first try.
- `auth reset` removes the keychain items from before profiles too: their record of the last
  try is in the vault it clears. Store the password again with `auth login --overwrite`.
- `wabhoa profile` is the account holder, not a login.

**The stored password**

- **A read sends it once in a run, and not again after a try that did not sign in**, until
  a person acts. Up to now every read of an expired session sent it again, refused or not,
  in every run. A `401` is `password_refused`, or `account_locked` when the portal's message
  says so; a message about an expired password is `password_needs_person`; a send with no
  answer, or a 500 or another error status but 400, 403, 404, 429 and 502-504, is
  `password_outcome_unknown`, which allows one more try after 15 minutes; so is a password the
  portal took whose session does not open the payment history. The wording on a `401` alone
  counts. `auth
  status` has `password_block`.
- With `auto_login` off an expired session sends nothing at all, and exits 3 with the login
  command.
- `auth retry` sends the password once more after a confirmation. `auth login` with a
  password stored and a record on it sends nothing; `--overwrite` stores another.
- Two commands at once send one password. A changed `username` stops the command, so a
  password does not go out under another name.

**New**

- Several logins side by side: `wabhoa profiles add|list|rename|remove|adopt|leftovers`.
  Their sign-ins are in an encrypted vault under one keychain item.
- `auth key` reads every keychain item the profile's commands can need. `auth reset` removes
  every entry of the vault and its key.
- **A command that nobody watches no longer waits for ever for the keychain.** Without a
  terminal it ends after 60 seconds with exit 3 (`key_not_read`). Do not run it again at
  once, since each run raises another dialog: answer the dialog, or run `wabhoa auth key
  --profile <NAME>` at the screen. `WABHOA_KEYCHAIN_WAIT` sets another wait in seconds, `0`
  for none.
- A missing, unknown or malformed `--profile` has a reason in the JSON error:
  `profile_required`, `profile_unknown`, `profile_invalid`. Exit 2.
- cli-common v0.57.0, up from v0.24.0.

### Rolling back

Install 0.3.3 (`cargo install --locked --git
https://github.com/property-toolbelt/westernalliancebank-hoa-cli --tag v0.3.3`, or its
release tarball) and drop `--profile` from your calls. It finds the adopted profile's
password, newest session and username where it left them.

0.3.3 drops `profiles` from `config.json` whenever it writes the file (`config set`,
`config unset`; and `auth logout --forget`, which deletes it). Before you run one of those
with 0.3.3, keep the current file, once:

```console
$ test ! -e ~/.config/wabhoa/config.json.profiles && cp ~/.config/wabhoa/config.json ~/.config/wabhoa/config.json.profiles
```

**Way back to 0.4.0**: install it, and if 0.3.3 rewrote the file, put the kept copy back,
once:

```console
$ test -e ~/.config/wabhoa/config.json.profiles && mv ~/.config/wabhoa/config.json.profiles ~/.config/wabhoa/config.json
```

That restores the profiles, and the top-level `username` as it was when you kept the copy:
check that it is the one the stored password belongs to (`wabhoa auth status --profile
<NAME>`; a `mismatch` means it is not, and `wabhoa auth login --overwrite --profile <NAME>`
stores the right password). If 0.3.3 stored another password while this release had recorded
that the old one was refused, commands stay stopped until `wabhoa auth retry --profile
<NAME>`, which sends the stored one, or a new `auth login --overwrite`.

**Leaving for good**: `wabhoa profiles remove <NAME> --force` for each profile you added (not
the adopted one, whose removal deletes the items 0.3.3 reads), then install 0.3.3 and delete
`~/.config/wabhoa/config.json.profiles`, `config.json.before-storage-names` and
`~/.config/wabhoa/vault` if present.

## v0.3.3 and earlier

See the GitHub releases.
