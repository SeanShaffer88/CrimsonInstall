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
