# Security Policy

## Reporting a vulnerability

Please report security issues privately via GitHub's
[security advisories](https://github.com/property-toolbelt/westernalliancebank-hoa-cli/security/advisories/new)
rather than a public issue.

## Threat model

`wabhoa` authenticates to a third-party property-management portal on behalf of
one owner and reads their financial data. The things worth protecting:

- **Each profile's portal password.** The adopted profile (`wabhoa profiles
  adopt`) keeps it in the OS keychain, service `piekstra.wabhoa`, account
  `password`, where releases before 0.4.0 read it. Every other profile keeps it
  in the vault entry `<storage name>/credentials`, encrypted under the key in
  that service's item `vault-key`. It is read at point of use, never logged,
  never placed on argv, and never written to disk in the clear.
- **What came of the password's last try**, beside it in the vault (for the
  adopted profile, an entry of its own): a random id of the password, and the
  reason, time and next allowed try of a try that did not sign in. Never the
  password. A refused password, a locked account or an expired password stops
  every later command before anything is sent, until `auth login --overwrite` or
  `auth retry`.
- **Each profile's session cookies**, in the keychain item `session` (adopted)
  or the vault entry: anyone holding them can read the account until the portal
  expires them. They are redacted from all output.
- **The config** (`~/.config/wabhoa/config.json`, owner-only): each profile's
  login email and storage name, and the adopted profile's email at the top. The
  first `profiles add`, `adopt` or `rename` of 0.4.0 keeps the file as it was in
  `config.json.before-storage-names`.
- **Pre-signed document URLs.** The portal returns S3 links that grant
  unauthenticated access to a document for ~5 minutes. `wabhoa documents get`
  fetches immediately; `--url` prints one only when explicitly asked. Never
  paste one into an issue or commit it.

## What this tool does not do

- It never mutates the portal — no payments, approvals, or profile changes.
- It talks only to the configured portal host and the S3 links that host
  returns. No telemetry, no third-party services.
- It hardcodes no secrets. `gitleaks` runs in CI over the full history.

## Handling credentials safely

Prefer piping from a password manager over typing:

```console
$ op read 'op://Private/your-portal-item/password' \
    | wabhoa auth set-credential --stdin --overwrite --profile <NAME>
```

`wabhoa auth logout --forget --profile <NAME>` removes that profile's password,
session and record. The profile, the other profiles and the shared settings stay.
`wabhoa auth reset` removes the vault, its key and the items from before profiles.
