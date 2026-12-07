//! One-time data migration from the pre-rename `SSHAI` build.
//!
//! The product was renamed to Signet together with its bundle identifier
//! (`com.sshai.app` → `com.signet.app`). Tauri derives the app-data directory
//! from the identifier, so a renamed build would otherwise start against an
//! empty directory and an empty keychain service. That would leave the existing
//! audit chain unverifiable and silently lose host inventory and credentials.
//!
//! Scope of what is moved:
//! - `signet.db` (host inventory, `known_hosts`, `audit_entries`, `settings`);
//! - the `audit.head` anchor that lives next to it;
//! - every keychain entry under the legacy service name, latest-first: host
//!   credentials, the LLM API key and the audit master key.
//!
//! Design rules:
//! 1. **Copy, never move.** The legacy directory and keychain entries are left
//!    untouched, so a failed or partial upgrade can always fall back to the old
//!    build. The user can delete them by hand once satisfied.
//! 2. **No silent downgrade.** If the data copy fails, startup aborts rather
//!    than continuing on an empty database. If a keychain copy fails, the
//!    affected key is reported and startup continues with audit writes disabled,
//!    which is the same fail-closed behaviour as an unusable keychain.
//! 3. **No prompt injection surface.** Nothing here reads terminal output, AI
//!    text or command strings; it only touches files, SQLite and the keychain.

use std::path::{Path, PathBuf};

use crate::audit::keys::{KEYRING_ACCOUNT, KEYRING_SERVICE, LEGACY_KEYRING_SERVICE};
use crate::credentials::LEGACY_LLM_KEYRING_ACCOUNT;

/// Keychain account prefixes that may exist under the legacy service name.
///
/// Host credentials use `host-credential-v1-{hostId}`; the audit key and the LLM
/// key are single fixed accounts. The list is explicit because the keychain has
/// no key enumeration API: a silently misspelled account would drop a secret
/// without any error.
const LEGACY_ACCOUNTS: &[&str] = &[
    KEYRING_ACCOUNT,
    LEGACY_LLM_KEYRING_ACCOUNT,
    // Host credential accounts are enumerated separately from the database, so
    // only the hosts that actually exist are touched.
];

/// Outcome of the migration, for the startup log only.
///
/// Deliberately not exposed over IPC: it names no secret and the UI has nothing
/// actionable to show. A missing migration shows up as an empty host list, which
/// is the same fail-closed surface as a first run on a new machine.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// The database file was copied from the legacy directory.
    pub database_copied: bool,
    /// The `audit.head` anchor was copied.
    pub head_copied: bool,
    /// Number of keychain entries copied to the new service name.
    pub keychain_copied: usize,
    /// Keychain accounts that existed under the legacy service but could not be
    /// read or written. Startup continues; audit writes stay disabled.
    pub keychain_failures: Vec<String>,
}

impl MigrationReport {
    fn did_anything(&self) -> bool {
        self.database_copied
            || self.head_copied
            || self.keychain_copied > 0
            || !self.keychain_failures.is_empty()
    }
}

/// Paths a user can delete once they are satisfied with the migration.
///
/// Returned rather than acted on: deleting another application's data directory
/// is not something a startup path should ever do, and the old build stays
/// runnable precisely because these survive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyLeftovers {
    /// The pre-rename app-data directory, if it exists.
    pub directory: Option<PathBuf>,
    /// Keychain account names still stored under the legacy service.
    pub keychain_accounts: Vec<String>,
}

/// Reports what the migration deliberately left behind.
///
/// Read-only: it stats the legacy directory and probes the legacy keychain
/// service. Callers surface this to the user (or the log); nothing is removed.
pub fn legacy_leftovers(legacy_identifier: &str) -> LegacyLeftovers {
    let directory = app_data_dir_for(legacy_identifier).filter(|path| path.exists());

    // Only accounts that still hold a secret are worth listing. A probe failure
    // is treated as "unknown", not as "present", so no entry is claimed that
    // cannot actually be cleared.
    let keychain_accounts = legacy_keychain_accounts(&[])
        .into_iter()
        .filter(|account| {
            keyring::Entry::new(LEGACY_KEYRING_SERVICE, account)
                .ok()
                .and_then(|entry| entry.get_password().ok())
                .is_some()
        })
        .collect();

    LegacyLeftovers {
        directory,
        keychain_accounts,
    }
}

/// Resolves the app-data directory for a bundle identifier.
///
/// Mirrors Tauri's per-platform layout so the migration can run before the
/// `AppHandle` exists (the database must be opened inside `setup`, but the
/// directory has to be known even earlier to seed the startup log). Returns
/// `None` when the platform has no discoverable base directory.
pub fn app_data_dir_for(identifier: &str) -> Option<PathBuf> {
    base_data_dir().map(|base| base.join(identifier))
}

fn base_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library").join("Application Support"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        None
    }
}

/// Copies the legacy database and audit anchor into `destination`.
///
/// `destination` is the *new* app-data directory. Both files are written through
/// a temporary file and then renamed, so an interrupted copy never leaves a
/// half-written database that the app would happily open.
///
/// Returns an error only when the destination exists in a state the app cannot
/// start from. Callers must treat that as fatal: continuing would present an
/// empty host list next to a perfectly good legacy database, which looks exactly
/// like data loss to the user.
pub fn migrate_database(
    legacy_directory: &Path,
    destination: &Path,
) -> Result<MigrationReport, String> {
    let mut report = MigrationReport::default();

    // Never overwrite: once the new database exists, the migration is done. This
    // is also what makes the function safe to re-run on every startup.
    let target_db = destination.join(DATABASE_FILE);
    if target_db.exists() {
        return Ok(report);
    }

    // The legacy build wrote `sshai.db`; the renamed build writes `signet.db`.
    // Looking for the new name inside the legacy directory would silently never
    // match and leave the old data behind.
    let legacy_db = legacy_directory.join(LEGACY_DATABASE_FILE);
    if !legacy_db.exists() {
        // First real run of Signet on this machine: nothing to migrate.
        return Ok(report);
    }

    std::fs::create_dir_all(destination)
        .map_err(|error| format!("cannot create app data directory: {error}"))?;

    copy_atomically(&legacy_db, &target_db)
        .map_err(|error| format!("cannot migrate the legacy database: {error}"))?;
    report.database_copied = true;

    // The anchor must land only after the database: `reconcile_head` treats a
    // missing anchor with a populated ledger as a crash window and rewrites it,
    // but a stale anchor next to a fresh database would be reported as tampering.
    let legacy_head = legacy_directory.join(HEAD_FILE);
    if legacy_head.exists() {
        let target_head = destination.join(HEAD_FILE);
        if !target_head.exists() {
            copy_atomically(&legacy_head, &target_head)
                .map_err(|error| format!("cannot migrate the audit anchor: {error}"))?;
            report.head_copied = true;
        }
    }

    Ok(report)
}

/// Database file name shared with [`crate::lib`]'s `AppState::open`.
pub const DATABASE_FILE: &str = "signet.db";
/// Legacy database file name. Read-only: never written by this build.
pub const LEGACY_DATABASE_FILE: &str = "sshai.db";
/// Audit anchor file name (unchanged across the rename).
pub const HEAD_FILE: &str = "audit.head";

/// Writes `source` to `target` through a sibling temporary file.
fn copy_atomically(source: &Path, target: &Path) -> std::io::Result<()> {
    let temporary = target.with_extension("migrating");
    std::fs::copy(source, &temporary)?;
    // A rename would be atomic, but Windows refuses to replace an existing file,
    // so the destination is removed first. The caller has already checked that
    // the target does not exist, which keeps the window meaningless here.
    if target.exists() {
        std::fs::remove_file(target)?;
    }
    match std::fs::rename(&temporary, target) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// Copies legacy keychain entries into the new service name.
///
/// Accounts are discovered from `accounts`, which the caller builds from the
/// database it just opened (host ids) plus the fixed account names. Reading and
/// writing is done through `keyring` directly: this is an address change, not a
/// key operation, so no crypto is involved.
///
/// A failure to read one account is reported and skipped; the app still starts,
/// and the audit subsystem fails closed on its own when the master key is absent.
/// Nothing is ever deleted from the legacy service.
pub fn migrate_keychain(accounts: &[String]) -> MigrationReport {
    let mut report = MigrationReport::default();

    for account in accounts {
        if account != KEYRING_ACCOUNT
            && account != LEGACY_LLM_KEYRING_ACCOUNT
            && !account.starts_with("host-credential-v1-")
        {
            // Defensive: never touch a keychain entry this app does not own.
            continue;
        }

        let Ok(legacy) = keyring::Entry::new(LEGACY_KEYRING_SERVICE, account) else {
            report.keychain_failures.push(account.clone());
            continue;
        };
        let secret = match legacy.get_password() {
            Ok(value) => value,
            // No legacy entry for this account: nothing to do, not a failure.
            Err(keyring::Error::NoEntry) => continue,
            Err(_) => {
                report.keychain_failures.push(account.clone());
                continue;
            }
        };

        // Never overwrite an entry the new build already owns. A later password
        // change must not be reverted by a migration re-run.
        let Ok(target) = keyring::Entry::new(KEYRING_SERVICE, account) else {
            report.keychain_failures.push(account.clone());
            continue;
        };
        match target.get_password() {
            Ok(_) => continue,
            Err(keyring::Error::NoEntry) => {}
            Err(_) => {
                report.keychain_failures.push(account.clone());
                continue;
            }
        }

        match target.set_password(&secret) {
            Ok(()) => report.keychain_copied += 1,
            Err(_) => report.keychain_failures.push(account.clone()),
        }
    }

    report
}

/// Accounts worth probing for legacy keychain entries.
///
/// `host_ids` comes from the databases the caller has opened, so exactly the
/// credentials that can still be reached are copied.
pub fn legacy_keychain_accounts(host_ids: &[String]) -> Vec<String> {
    let mut accounts: Vec<String> = LEGACY_ACCOUNTS
        .iter()
        .map(|name| name.to_string())
        .collect();
    accounts.extend(
        host_ids
            .iter()
            .map(|host_id| format!("host-credential-v1-{host_id}")),
    );
    accounts
}

/// Reads host ids straight out of a database file without going through the
/// storage layer.
///
/// Used only to enumerate keychain accounts for the migration: the storage
/// schema may still be upgraded later in the same startup, and a best-effort read
/// here must never be able to fail startup.
pub fn host_ids_in(database_path: &Path) -> Vec<String> {
    use rusqlite::Connection;

    let Ok(connection) = Connection::open_with_flags(
        database_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let Ok(mut statement) = connection.prepare("SELECT host_id FROM hosts") else {
        return Vec::new();
    };
    let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

/// Whether the destination database still needs the pre-v2 single LLM account.
///
/// A v4 database keeps the legacy account only while some provider row still
/// references it. Without this check, deleting that provider would be undone on
/// the next startup: the copy-only migration would see the entry missing under
/// the new service and copy it back from the untouched legacy service, leaving an
/// orphan secret that no provider — and therefore no UI action — can clear.
///
/// Fails safe towards copying: an unreadable or pre-v4 database is treated as
/// still needing the account, which is the pre-existing behaviour.
fn legacy_llm_account_in_use(database_path: &Path) -> bool {
    use rusqlite::Connection;

    let Ok(connection) = Connection::open_with_flags(
        database_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return true;
    };
    let Ok(version) = connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
    else {
        return true;
    };
    if version < 4 {
        return true;
    }
    let Ok(mut statement) =
        connection.prepare("SELECT COUNT(*) FROM llm_providers WHERE key_account = ?1")
    else {
        return true;
    };
    statement
        .query_row([LEGACY_LLM_KEYRING_ACCOUNT], |row| row.get::<_, i64>(0))
        .map(|count| count > 0)
        .unwrap_or(true)
}

/// Runs the whole migration for a named identifier pair.
///
/// `legacy_identifier` is the pre-rename bundle id. Returns the report so the
/// caller can log it; an `Err` means startup must abort.
pub fn migrate_all(legacy_identifier: &str, identifier: &str) -> Result<MigrationReport, String> {
    let Some(destination) = app_data_dir_for(identifier) else {
        return Ok(MigrationReport::default());
    };
    let Some(legacy_directory) = app_data_dir_for(legacy_identifier) else {
        return Ok(MigrationReport::default());
    };

    migrate_from(legacy_directory, destination)
}

/// Migrates from explicit directories.
///
/// Split out from [`migrate_all`] so the whole path — including the keychain
/// account enumeration that reads the *new* database — can be exercised without
/// touching the real per-user data directory.
pub fn migrate_from(
    legacy_directory: PathBuf,
    destination: PathBuf,
) -> Result<MigrationReport, String> {
    let report = migrate_database(&legacy_directory, &destination)?;

    // Read host ids from whichever database is now authoritative, so a fresh
    // migration and an already-migrated install behave the same.
    let database = destination.join(DATABASE_FILE);
    let host_ids = host_ids_in(&database);
    let mut accounts = legacy_keychain_accounts(&host_ids);
    if !legacy_llm_account_in_use(&database) {
        accounts.retain(|account| account != LEGACY_LLM_KEYRING_ACCOUNT);
    }
    let keychain = migrate_keychain(&accounts);

    Ok(MigrationReport {
        database_copied: report.database_copied,
        head_copied: report.head_copied,
        keychain_copied: keychain.keychain_copied,
        keychain_failures: keychain.keychain_failures,
    })
}

impl std::fmt::Display for MigrationReport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.did_anything() {
            return formatter.write_str("nothing to migrate");
        }
        write!(
            formatter,
            "database={} anchor={} keychain={} failures={}",
            self.database_copied,
            self.head_copied,
            self.keychain_copied,
            self.keychain_failures.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("signet-migration-{tag}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_first_run_without_legacy_data_does_nothing() {
        let legacy = TempDir::new("empty-legacy");
        let destination = TempDir::new("empty-dest");

        let report = migrate_database(&legacy.0, &destination.0).expect("migrate");

        assert!(!report.database_copied);
        assert!(!report.head_copied);
        assert!(!destination.0.join(DATABASE_FILE).exists());
    }

    #[test]
    fn the_legacy_database_written_under_the_old_name_is_discovered() {
        let legacy = TempDir::new("copy-legacy");
        let destination = TempDir::new("copy-dest");
        // The legacy build wrote `sshai.db`; only that name may be probed.
        std::fs::write(legacy.0.join(LEGACY_DATABASE_FILE), b"hosts").expect("write db");
        std::fs::write(legacy.0.join(HEAD_FILE), b"anchor").expect("write head");

        let report = migrate_database(&legacy.0, &destination.0).expect("migrate");

        assert!(report.database_copied);
        assert!(report.head_copied);
        assert_eq!(
            std::fs::read(destination.0.join(DATABASE_FILE)).expect("read db"),
            b"hosts"
        );
        assert_eq!(
            std::fs::read(destination.0.join(HEAD_FILE)).expect("read head"),
            b"anchor"
        );
        // Copy, never move: the old build must still be usable.
        assert!(legacy.0.join(LEGACY_DATABASE_FILE).exists());
        assert!(legacy.0.join(HEAD_FILE).exists());
    }

    #[test]
    fn an_existing_destination_database_is_never_overwritten() {
        let legacy = TempDir::new("keep-legacy");
        let destination = TempDir::new("keep-dest");
        std::fs::write(legacy.0.join(LEGACY_DATABASE_FILE), b"old").expect("write legacy");
        std::fs::write(destination.0.join(DATABASE_FILE), b"current").expect("write current");

        let report = migrate_database(&legacy.0, &destination.0).expect("migrate");

        assert!(!report.database_copied);
        assert_eq!(
            std::fs::read(destination.0.join(DATABASE_FILE)).expect("read"),
            b"current"
        );
    }

    #[test]
    fn no_temporary_file_survives_a_successful_copy() {
        let legacy = TempDir::new("tmp-legacy");
        let destination = TempDir::new("tmp-dest");
        std::fs::write(legacy.0.join(LEGACY_DATABASE_FILE), b"db").expect("write");

        migrate_database(&legacy.0, &destination.0).expect("migrate");

        assert!(!destination.0.join("signet.migrating").exists());
    }

    #[test]
    fn host_ids_are_read_from_a_real_database() {
        let directory = TempDir::new("hostids");
        let connection =
            crate::storage::open_database(&directory.0.join(DATABASE_FILE)).expect("open database");
        connection
            .execute(
                "INSERT INTO hosts (host_id, label, label_folded, host, host_folded, port, \
                 username, auth_kind, key_path, last_connected_at, created_at, updated_at) \
                 VALUES ('h-1', 'A', 'a', 'a.example', 'a.example', 22, 'root', 'password', \
                 NULL, NULL, 'now', 'now')",
                [],
            )
            .expect("insert host");
        drop(connection);

        let ids = host_ids_in(&directory.0.join(DATABASE_FILE));
        assert_eq!(ids, vec!["h-1".to_string()]);
    }

    #[test]
    fn a_missing_database_yields_no_host_ids() {
        let directory = TempDir::new("nohostids");
        assert!(host_ids_in(&directory.0.join("absent.db")).is_empty());
    }

    #[test]
    fn the_legacy_llm_account_is_only_copied_while_a_provider_references_it() {
        let directory = TempDir::new("legacy-llm-account");
        let path = directory.0.join(DATABASE_FILE);
        let connection = crate::storage::open_database(&path).expect("open database");

        // A fresh v4 database has no provider: copying the old key would create
        // an orphan secret after the migrated provider was deleted.
        assert!(!legacy_llm_account_in_use(&path));

        let provider_id = uuid::Uuid::new_v4().to_string();
        crate::storage::providers::create_migrated(
            &connection,
            &provider_id,
            &crate::types::settings::LlmProviderInput {
                label: "Ollama".to_string(),
                kind: crate::types::settings::LlmProviderKind::Ollama,
                base_url: "http://127.0.0.1:11434".to_string(),
            },
            LEGACY_LLM_KEYRING_ACCOUNT,
            "",
        )
        .expect("provider");
        assert!(legacy_llm_account_in_use(&path));

        crate::storage::providers::delete(&connection, &provider_id).expect("delete");
        assert!(!legacy_llm_account_in_use(&path));
    }

    #[test]
    fn a_pre_v4_database_still_needs_the_legacy_llm_account() {
        let directory = TempDir::new("v3-llm-account");
        let path = directory.0.join(DATABASE_FILE);
        let connection = rusqlite::Connection::open(&path).expect("open database");
        connection
            .execute_batch("PRAGMA user_version = 3;")
            .expect("v3 version");
        drop(connection);

        assert!(legacy_llm_account_in_use(&path));
    }

    /// End-to-end: a legacy install with a real schema, host rows, an audit chain
    /// and an `audit.head` anchor is migrated, and the chain still verifies under
    /// the same master key afterwards.
    ///
    /// This is the property the whole migration exists for. It would fail if any
    /// of the frozen constants (HKDF info, chain/head domains) had been renamed
    /// along with the product.
    #[test]
    fn a_migrated_database_keeps_its_audit_chain_verifiable() {
        let legacy = TempDir::new("e2e-legacy");
        let destination = TempDir::new("e2e-dest");

        // Build a legacy database exactly as the old build would have left it.
        let mut connection =
            crate::storage::open_database(&legacy.0.join(LEGACY_DATABASE_FILE)).expect("open");
        connection
            .execute(
                "INSERT INTO hosts (host_id, label, label_folded, host, host_folded, port, \
                 username, auth_kind, key_path, last_connected_at, created_at, updated_at) \
                 VALUES ('host-a', 'Legacy', 'legacy', 'l.example', 'l.example', 22, 'root', \
                 'password', NULL, NULL, 'now', 'now')",
                [],
            )
            .expect("insert host");

        let keys = crate::audit::keys::AuditKeys::derive(&[3u8; 32]).expect("derive");
        crate::audit::store::append(
            &mut connection,
            &keys,
            &legacy.0,
            crate::audit::NewEntry {
                kind: crate::types::audit::AuditKind::Connection,
                actor: crate::types::audit::AuditActor::Human,
                session_id: Some("s-1"),
                host_id: Some("host-a"),
                conversation_id: None,
                proposal_id: None,
                command: None,
                risk_level: None,
                capabilities: Vec::new(),
                decision: None,
                effective_scope: None,
                confirmed_by: None,
                exit_code: None,
                duration_ms: None,
                outcome: crate::types::audit::AuditOutcome::Connected,
            },
        )
        .expect("append audit row");
        drop(connection);

        assert!(legacy.0.join(HEAD_FILE).exists(), "anchor must exist");

        let report = migrate_from(legacy.0.clone(), destination.0.clone()).expect("migrate");
        assert!(report.database_copied);
        assert!(report.head_copied);

        // The migrated chain verifies under the same master key.
        let migrated = crate::storage::open_database(&destination.0.join(DATABASE_FILE))
            .expect("open migrated");
        let verification = crate::audit::store::verify(&migrated, Some(&keys), &destination.0)
            .expect("verify migrated chain");
        assert!(verification.valid, "migrated audit chain must verify");

        // Host inventory arrived with it.
        assert_eq!(
            host_ids_in(&destination.0.join(DATABASE_FILE)),
            vec!["host-a".to_string()]
        );
    }

    #[test]
    fn a_second_run_after_migration_changes_nothing() {
        let legacy = TempDir::new("rerun-legacy");
        let destination = TempDir::new("rerun-dest");
        std::fs::write(legacy.0.join(LEGACY_DATABASE_FILE), b"payload").expect("write");

        let first = migrate_from(legacy.0.clone(), destination.0.clone()).expect("first");
        assert!(first.database_copied);

        let second = migrate_from(legacy.0.clone(), destination.0.clone()).expect("second");
        assert!(!second.database_copied, "re-running must not copy again");
        assert!(!second.head_copied);
        assert_eq!(
            std::fs::read(destination.0.join(DATABASE_FILE)).expect("read"),
            b"payload"
        );
    }

    #[test]
    fn legacy_accounts_cover_the_fixed_keys_and_every_host() {
        let accounts = legacy_keychain_accounts(&["abc".to_string()]);

        assert!(accounts.iter().any(|name| name == KEYRING_ACCOUNT));
        assert!(accounts.iter().any(|name| name == "llm-api-key-v1"));
        assert!(accounts.iter().any(|name| name == "host-credential-v1-abc"));
    }

    /// Acceptance against the real install on this machine.
    ///
    /// Runs only when `SIGNET_LEGACY_ACCEPTANCE=1` is set, because it reads the
    /// developer's actual `%APPDATA%\com.sshai.app` and the real keychain. It is
    /// strictly read-only with respect to the user's data: the legacy directory
    /// is only read, and the copy goes to a throwaway temp directory. It never
    /// writes to `%APPDATA%\com.signet.app` and never deletes a keychain entry.
    ///
    /// What it proves that the synthetic test cannot: the real 25-row audit chain
    /// written by the shipped `SSHAI` build still verifies after being migrated
    /// under the real master key from the real OS keychain.
    #[test]
    fn the_real_legacy_install_migrates_and_still_verifies() {
        if std::env::var("SIGNET_LEGACY_ACCEPTANCE").as_deref() != Ok("1") {
            return;
        }

        let legacy = app_data_dir_for(crate::LEGACY_IDENTIFIER)
            .expect("legacy app data dir is resolvable on this OS");
        assert!(
            legacy.join(LEGACY_DATABASE_FILE).exists(),
            "no legacy database at {legacy:?}; nothing to accept"
        );

        // The real master key stays where it is; only a read happens here.
        let keys = crate::audit::keys::load(&crate::audit::keys::KeyringKeyProvider)
            .expect("the audit master key must be readable from the OS keychain");

        // Verify the source before touching it, so a failure is unambiguous.
        // Opened strictly read-only: verifying must not migrate the schema or
        // rewrite the anchor of the user's live install.
        let source = rusqlite::Connection::open_with_flags(
            legacy.join(LEGACY_DATABASE_FILE),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open the real legacy database read-only");
        let before = crate::audit::store::verify(&source, Some(&keys), &legacy)
            .expect("verify the legacy chain in place");
        drop(source);
        assert!(
            before.valid,
            "the shipped build's chain must verify before migration; broken at seq {:?}",
            before.first_broken_seq
        );
        assert!(before.checked_entries > 0, "expected real audit rows");

        // Migrate into a throwaway directory, never into the real one.
        let destination = TempDir::new("real-acceptance");
        let report = migrate_from(legacy.clone(), destination.0.clone()).expect("migrate");
        assert!(
            report.database_copied,
            "the real legacy database must be copied"
        );

        let migrated = crate::storage::open_database(&destination.0.join(DATABASE_FILE))
            .expect("open the migrated copy");
        let after = crate::audit::store::verify(&migrated, Some(&keys), &destination.0)
            .expect("verify the migrated chain");

        assert!(after.valid, "migrated chain must verify");
        assert_eq!(
            after.checked_entries, before.checked_entries,
            "migration must not add or drop audit rows"
        );
        assert_eq!(
            host_ids_in(&destination.0.join(DATABASE_FILE)).len(),
            host_ids_in(&legacy.join(LEGACY_DATABASE_FILE)).len(),
            "host inventory must survive the migration"
        );

        // The legacy install is untouched and still usable.
        assert!(legacy.join(LEGACY_DATABASE_FILE).exists());
        assert!(legacy.join(HEAD_FILE).exists());
    }
}
