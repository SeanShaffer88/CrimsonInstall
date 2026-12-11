use crimsoninstall::cli::{elevated_result_mode, parse_args, EXIT_WIZARD_WARNINGS};

#[test]
fn system_wizard_does_not_treat_a_started_or_failed_process_as_success() {
    assert_eq!(elevated_result_mode(Some(0)), 1);
    assert_eq!(
        elevated_result_mode(Some(u32::from(EXIT_WIZARD_WARNINGS))),
        3
    );
    assert_eq!(elevated_result_mode(Some(1)), 0);
    assert_eq!(elevated_result_mode(Some(2)), 0);
    assert_eq!(elevated_result_mode(None), 0);
}

#[test]
fn special_wizard_result_does_not_change_ordinary_silent_install() {
    let mut args = ["--install", "--silent", "--scope", "system"]
        .map(str::to_string)
        .to_vec();
    assert!(!parse_args(&args).unwrap().wizard_result);
    args.push("--wizard-result".into());
    assert!(parse_args(&args).unwrap().wizard_result);
}

#[test]
fn progress_mode_is_only_for_the_internal_elevated_wizard() {
    use crimsoninstall::cli::{elevated_result_mode, parse_args, EXIT_WIZARD_CANCELLED};

    let args = [
        "--install",
        "--scope",
        "system",
        "--silent",
        "--wizard-result",
        "--wizard-progress",
    ]
    .map(String::from);
    assert!(parse_args(&args).unwrap().wizard_progress);
    assert_eq!(
        elevated_result_mode(Some(u32::from(EXIT_WIZARD_CANCELLED))),
        2
    );
    for bad_flag in [
        "--dry-run",
        "--launch",
        "--repair",
        "--json",
        "--log-to-install-dir",
        "--uninstall",
    ] {
        let mut changed = args.to_vec();
        changed.push(bad_flag.into());
        assert!(parse_args(&changed).is_err(), "{bad_flag}");
    }
    for missing in ["--silent", "--wizard-result"] {
        let changed: Vec<_> = args
            .iter()
            .filter(|arg| arg.as_str() != missing)
            .cloned()
            .collect();
        assert!(parse_args(&changed).is_err(), "{missing}");
    }
    let mut user = args;
    user[2] = "user".into();
    assert!(parse_args(&user).is_err());
}
