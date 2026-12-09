//! Downgrade decision tests: the installer window asks for consent on
//! exactly the condition the install guard refuses on — an own install
//! whose recorded version is strictly newer than this installer's.
//! Repair never counts, and a record without a version never counts.

use crimsoninstall::install::downgrade_installed_version;
use crimsoninstall::{parse_install_json, InstalledRecord};

fn record(version: Option<&str>) -> Option<InstalledRecord> {
    let field = match version {
        Some(v) => format!(", \"version\": \"{v}\""),
        None => String::new(),
    };
    parse_install_json(&format!(
        "{{\"program_name\": \"App\", \"exe_name\": \"app.exe\", \"install_dir\": \"C:\\\\App\", \"scope\": \"user\"{field}}}"
    ))
}

#[test]
fn newer_install_is_a_downgrade() {
    let prior = record(Some("2.6.9"));
    assert_eq!(
        downgrade_installed_version(prior.as_ref(), "2.6.8", false),
        Some("2.6.9".to_string())
    );
}

#[test]
fn equal_version_is_not_a_downgrade() {
    let prior = record(Some("2.6.9"));
    assert_eq!(
        downgrade_installed_version(prior.as_ref(), "2.6.9", false),
        None
    );
}

#[test]
fn older_install_is_not_a_downgrade() {
    let prior = record(Some("2.6.8"));
    assert_eq!(
        downgrade_installed_version(prior.as_ref(), "2.6.9", false),
        None
    );
}

#[test]
fn repair_is_not_a_downgrade() {
    let prior = record(Some("2.6.9"));
    assert_eq!(
        downgrade_installed_version(prior.as_ref(), "2.6.8", true),
        None
    );
}

#[test]
fn missing_record_is_not_a_downgrade() {
    assert_eq!(downgrade_installed_version(None, "2.6.8", false), None);
}

#[test]
fn record_without_version_is_not_a_downgrade() {
    let prior = record(None);
    assert_eq!(
        downgrade_installed_version(prior.as_ref(), "2.6.8", false),
        None
    );
}
