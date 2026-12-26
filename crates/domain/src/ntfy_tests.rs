use super::*;

#[test]
fn debug_auth_redacts_secrets() {
    let bearer = format!("{:?}", NtfyAuth::Bearer("super-secret-tok".to_owned()));
    assert!(!bearer.contains("super-secret-tok"));
    assert!(bearer.contains("[REDACTED]"));

    let basic = format!(
        "{:?}",
        NtfyAuth::Basic {
            username: "alice".to_owned(),
            password: "super-secret-password".to_owned(),
        }
    );
    assert!(basic.contains("alice"));
    assert!(!basic.contains("super-secret-password"));
    assert!(basic.contains("[REDACTED]"));
}

#[test]
fn topic_tags_and_url_helpers_validate_and_normalize() {
    assert!(is_valid_ntfy_topic("bigbrother_alerts-1"));
    assert!(!is_valid_ntfy_topic(""));
    assert!(!is_valid_ntfy_topic("bad topic"));
    assert!(!is_valid_ntfy_topic("bad/topic"));
    assert!(!is_valid_ntfy_topic("bad?topic"));
    assert!(!is_valid_ntfy_topic("bad#topic"));

    assert_eq!(
        normalize_ntfy_tags(vec![
            "  film ".to_owned(),
            "".to_owned(),
            "   ".to_owned(),
            "warning".to_owned()
        ]),
        vec!["film".to_owned(), "warning".to_owned()]
    );

    assert_eq!(
        validate_ntfy_server_url(" https://example.com/ntfy/ ").unwrap(),
        "https://example.com/ntfy"
    );
    assert_eq!(parse_ntfy_server_url(""), Err(NtfyServerUrlError::Empty));
    assert!(matches!(
        parse_ntfy_server_url("///"),
        Err(NtfyServerUrlError::Malformed(_))
    ));
    assert_eq!(
        parse_ntfy_server_url("ftp://example.com"),
        Err(NtfyServerUrlError::UnsupportedScheme)
    );
    assert!(matches!(
        parse_ntfy_server_url("https://"),
        Err(NtfyServerUrlError::Malformed(_))
    ));
    assert!(validate_ntfy_server_url("not-a-url").is_err());
}

#[test]
fn merge_ntfy_tags_trims_skips_empty_and_dedups_preserving_order() {
    let defaults = vec![
        " media ".to_owned(),
        "".to_owned(),
        "alert".to_owned(),
        "media".to_owned(),
    ];
    let message = vec![
        "  alert ".to_owned(),
        "import".to_owned(),
        "   ".to_owned(),
        "movie".to_owned(),
        "import".to_owned(),
    ];
    assert_eq!(
        merge_ntfy_tags(&defaults, &message),
        vec![
            "media".to_owned(),
            "alert".to_owned(),
            "import".to_owned(),
            "movie".to_owned()
        ]
    );
}

#[test]
fn validate_ntfy_config_collects_all_errors_in_field_order() {
    let input = NtfyConfigInput {
        server_url: "ftp://invalid.example",
        topic: "bad/topic",
        token: "tk_1",
        username: "alice",
        password: "pw",
        title: None,
        priority: Some(6),
    };
    let errs = validate_ntfy_config(&input, NtfyValidationOptions::default()).unwrap_err();
    assert_eq!(
        errs,
        vec![
            NtfyConfigError::InvalidServerUrl(NtfyServerUrlError::UnsupportedScheme),
            NtfyConfigError::InvalidTopic("bad/topic".to_owned()),
            NtfyConfigError::Auth(NtfyAuthConfigError::Conflict),
            NtfyConfigError::PriorityOutOfRange(6),
        ]
    );
}

#[test]
fn validate_ntfy_config_honors_options_and_defaults() {
    let defaulted = validate_ntfy_config(
        &NtfyConfigInput {
            server_url: "   ",
            topic: "",
            token: "tk_1",
            username: "alice",
            password: "",
            title: Some("   "),
            priority: None,
        },
        NtfyValidationOptions {
            default_empty_server_url: true,
            require_topic: false,
            validate_auth: false,
        },
    )
    .unwrap();
    assert_eq!(defaulted.server_url, DEFAULT_NTFY_SERVER_URL);
    assert_eq!(defaulted.topic, "");
    assert_eq!(defaulted.auth, NtfyAuth::None);
    assert_eq!(defaulted.title, DEFAULT_NTFY_TITLE);
    assert_eq!(defaulted.priority, None);

    let required_errs = validate_ntfy_config(
        &NtfyConfigInput {
            server_url: "https://ntfy.example.com/",
            topic: "   ",
            token: "",
            username: "ops",
            password: "pw",
            title: Some(" 媒体提醒 "),
            priority: Some(4),
        },
        NtfyValidationOptions::default(),
    )
    .unwrap_err();
    assert_eq!(required_errs, vec![NtfyConfigError::EmptyTopic]);

    let valid = validate_ntfy_config(
        &NtfyConfigInput {
            server_url: "https://ntfy.example.com/",
            topic: " alerts ",
            token: "",
            username: " ops ",
            password: " pw ",
            title: Some(" 媒体提醒 "),
            priority: Some(4),
        },
        NtfyValidationOptions::default(),
    )
    .unwrap();
    assert_eq!(valid.server_url, "https://ntfy.example.com");
    assert_eq!(valid.topic, "alerts");
    assert_eq!(
        valid.auth,
        NtfyAuth::Basic {
            username: "ops".to_owned(),
            password: " pw ".to_owned(),
        }
    );
    assert_eq!(valid.title, "媒体提醒");
    assert_eq!(valid.priority, Some(4));
    assert!(!format!("{valid:?}").contains(" pw "));
}
