//! Domain command modules. Each read emits a `schema`-tagged DTO in `--json`
//! mode and a shaped table/kv view in text mode.

pub mod api;
pub mod documents;
pub mod methods;
pub mod notifications;
pub mod payments;
pub mod profile;
pub mod properties;
pub mod scheduled;
pub mod summary;
pub mod writes;

use pk_cli_core::{CliError, CommonArgs};
use serde_json::Value;

use crate::account::Account;
use crate::client::Portal;

// §1.4's output contract now lives in the shared crate; re-exported so the
// command modules keep their short `use super::{emit, table_view}`.
pub use pk_cli_core::output::{rows_of as items, table_view};

/// Portal paths the reads share.
pub const PAYMENT_PAGE: &str = "/Payment/MakePayment";
pub const HISTORY_PAGE: &str = "/Payment/PaymentHistory";
pub const HISTORY_SEARCH: &str = "/Payment/PaymentHistorySearch";
pub const DASHBOARD_CONTENT: &str = "/DashboardContent";
pub const NOTIFICATIONS_PAGE: &str = "/Notifications/List";
pub const STATEMENTS_PAGE: &str = "/Properties/StatementHistory";
pub const STATEMENT_BYTES: &str = "/Statements/GetStatementByteArray";
pub const PROFILE_PAGE: &str = "/Account/Profile";
pub const PAYMENT_OPTIONS: &str = "/Homeowner/PreSelectedPaymentOptions";

/// What a command that reads the account has: the family's flags, and the account of
/// `--profile`.
pub struct Ctx<'a> {
    pub common: &'a CommonArgs,
    pub account: &'a Account<'a>,
}

impl Ctx<'_> {
    /// Run a read against the portal with the profile's session, signing in again
    /// once in the run if it has lapsed, through the one place that sends a password
    /// (`Account::send`). A password whose last try did not sign in is not sent.
    ///
    /// This portal expires sessions within a day, so without this nearly every
    /// first command of the day would fail with exit 3.
    ///
    /// **Reads only.** `op` runs twice on the recovery path.
    pub fn read<T>(&self, op: impl Fn(&Portal) -> Result<T, CliError>) -> Result<T, CliError> {
        self.account.read(op)
    }
}

/// Emit a DTO, taking the `--json` flag off the context.
///
/// A thin adapter over `pk_cli_core::output::emit`, which owns the contract.
pub fn emit(ctx: &Ctx, schema: &str, payload: Value, text: impl FnOnce(&Value)) {
    pk_cli_core::output::emit(ctx.common.json, schema, payload, text)
}

/// Print a "nothing here" line to stderr, so stdout stays a clean (empty)
/// data stream for pipelines.
pub fn note_empty(ctx: &Ctx, what: &str) {
    if !ctx.common.quiet {
        eprintln!("no {what} found");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    #[test]
    fn table_view_selects_and_skips_missing() {
        let rows = table_view(
            &[json!({"a": 1, "b": 2, "c": 3}), json!({"a": 4})],
            &["a", "c"],
        );
        assert_eq!(rows[0], json!({"a": 1, "c": 3}));
        // Absent columns are omitted rather than nulled (SPEC: omit-don't-null).
        assert_eq!(rows[1], json!({"a": 4}));
    }

    #[test]
    fn items_tolerates_a_missing_or_wrong_typed_field() {
        assert_eq!(
            items(&json!({"xs": [1, 2]}), "xs"),
            vec![json!(1), json!(2)]
        );
        assert!(items(&json!({}), "xs").is_empty());
        assert!(items(&json!({"xs": "not an array"}), "xs").is_empty());
    }
}
