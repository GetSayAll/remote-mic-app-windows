use super::*;
use serde_json::json;

fn shortcut_action(keys: &[KeyCode]) -> ButtonAction {
    ButtonAction::Shortcut {
        chord: KeyChord {
            keys: keys.to_vec(),
        },
    }
}

fn sample_settings() -> AppSettings {
    AppSettings {
        gain_db: 6.0,
        application_language: AppLanguage::English,
        open_window_at_launch: false,
        check_prerelease_updates: true,
        theme_preference: ThemePreference::Dark,
        app_icon: AppIconIdentifier::Standard,
        launch_at_login: true,
        voice_input_tool: Some(VoiceInputTool::Other),
        lock_mapping_selection: false,
        local_transcript_history_enabled: true,
        local_original_audio_recording_enabled: false,
        audio_endpoint_id: Some("endpoint-id".to_owned()),
        audio_endpoint_name: Some("音频设备".to_owned()),
        ..AppSettings::default()
    }
}

fn mac_file_json() -> serde_json::Value {
    json!({
        "formatVersion": 1,
        "gainDB": 12.0,
        "selectedAudioDeviceUID": "AppleHDAEngineOutput:1B,0,1,1:0",
        "customMappingEnabled": true,
        "buttonBindings": {
            "back": "deleteBackward",
            "ok": "returnKey",
            "menu": "contextMenu",
            "tv": "appSwitcher",
            "power": "escape",
            "home": "showDesktop",
            "volume_up": "volumeUp",
            "volume_down": "volumeDown",
            "mute": "volumeMute",
            "left": "commandCopy",
            "right": "customShortcut",
            "up": "openWeChat",
            "down": "openCodex"
        },
        "buttonShortcuts": {
            "right": {
                "keyCode": 1,
                "modifierFlagsRawValue": 0x12000Au64,
                "keyLabel": "S"
            }
        },
        "secondaryButtonBindings": {
            "ok": {
                "doubleClick": {
                    "action": "customShortcut",
                    "shortcut": {
                        "keyCode": 3,
                        "modifierFlagsRawValue": 0x100000u64,
                        "keyLabel": "F"
                    }
                },
                "longPress": { "action": "openChrome" }
            },
            "tv": {
                "doubleClick": { "action": "disabled" }
            }
        },
        "applicationLanguage": "zh-Hans",
        "showDockIcon": true,
        "openMainWindowAtLaunch": false,
        "checksForPreReleaseUpdates": true,
        "voiceKeyMode": "right_option",
        "customApplicationProfiles": [
            {
                "id": "8B7C0776-7E47-4A4C-95D5-8AEE5D9A25B5",
                "displayName": "Example",
                "bundleIdentifier": "com.example.app",
                "applicationPath": "/Applications/Example.app",
                "focusStrategy": "none"
            }
        ]
    })
}

#[test]
fn windows_export_keeps_the_mac_contract() {
    let mut mappings = ButtonMappings::default();
    mappings.actions.insert(
        RemoteButton::Ok,
        ButtonActions {
            single: shortcut_action(&[KeyCode::Control, KeyCode::Shift, KeyCode::Digit5]),
            ..ButtonActions::default()
        },
    );
    mappings.actions.insert(
        RemoteButton::Tv,
        ButtonActions {
            single: ButtonAction::OpenApp {
                target: "wechat".to_owned(),
            },
            ..ButtonActions::default()
        },
    );
    mappings.actions.insert(
        RemoteButton::Back,
        ButtonActions {
            single: shortcut_action(&[KeyCode::Escape]),
            ..ButtonActions::default()
        },
    );
    mappings.actions.insert(
        RemoteButton::Menu,
        ButtonActions {
            single: ButtonAction::RunMacro {
                macro_id: "m1".to_owned(),
                macro_version: "1".to_owned(),
            },
            ..ButtonActions::default()
        },
    );

    let outcome = build_export(&sample_settings(), &mappings);
    assert_eq!(outcome.unconvertible_actions, 1);
    let file = &outcome.file;
    assert_eq!(file.format_version, FORMAT_VERSION);
    assert_eq!(
        file.button_bindings.get("ok").map(String::as_str),
        Some("customShortcut")
    );
    assert_eq!(
        file.button_bindings.get("tv").map(String::as_str),
        Some("openWeChat")
    );
    assert_eq!(
        file.button_bindings.get("back").map(String::as_str),
        Some("escape")
    );
    assert!(!file.button_bindings.contains_key("menu"));
    let shortcut = file
        .button_shortcuts
        .get("ok")
        .expect("custom shortcut exported");
    assert_eq!(shortcut.key_code, 23);
    assert_eq!(
        shortcut.modifier_flags_raw_value,
        MAC_FLAG_COMMAND | MAC_DEV_LEFT_COMMAND | MAC_FLAG_SHIFT | MAC_DEV_LEFT_SHIFT
    );
    assert_eq!(shortcut.key_label, "5");

    // 所有写进 buttonBindings 的动作名都必须是 Mac 认识的枚举值，
    // 否则 Mac 的 JSONDecoder 会整份拒收。
    assert!(file
        .button_bindings
        .values()
        .all(|action| is_known_mac_action(action)));

    let value = serde_json::to_value(file).unwrap();
    for key in [
        "formatVersion",
        "gainDB",
        "selectedAudioDeviceUID",
        "customMappingEnabled",
        "buttonBindings",
        "buttonShortcuts",
        "secondaryButtonBindings",
        "applicationLanguage",
        "showDockIcon",
        "buttonMappings",
        "windows",
    ] {
        assert!(value.get(key).is_some(), "missing key {key}");
    }
    assert_eq!(value["windows"]["themePreference"], "dark");
    assert_eq!(value["windows"]["voiceInputTool"], "other");
    assert_eq!(value["windows"]["audioEndpointId"], "endpoint-id");
}

#[test]
fn toggle_dark_mode_action_round_trips_between_platforms() {
    let mac = json!({
        "formatVersion": 1,
        "gainDB": 6.0,
        "selectedAudioDeviceUID": "",
        "customMappingEnabled": true,
        "buttonBindings": {
            "power": "toggleDarkMode"
        },
        "buttonShortcuts": {},
        "secondaryButtonBindings": {},
        "applicationLanguage": "zh-Hans",
        "showDockIcon": true
    });
    let parsed = parse_import(mac.to_string().as_bytes()).expect("valid mac file");
    assert!(parsed
        .notices
        .iter()
        .all(|notice| notice.code != NOTICE_UNSUPPORTED_ACTIONS));
    let ImportedMappings::Converted(mappings) = parsed.mappings else {
        panic!("mac file must convert");
    };
    assert_eq!(
        mappings.actions[&RemoteButton::Power].single,
        ButtonAction::ToggleDarkMode
    );

    let mut windows_mappings = ButtonMappings::default();
    windows_mappings.actions.insert(
        RemoteButton::Power,
        ButtonActions {
            single: ButtonAction::ToggleDarkMode,
            ..ButtonActions::default()
        },
    );
    let outcome = build_export(&sample_settings(), &windows_mappings);
    assert_eq!(outcome.unconvertible_actions, 0);
    assert_eq!(
        outcome
            .file
            .button_bindings
            .get("power")
            .map(String::as_str),
        Some("toggleDarkMode")
    );
}

#[test]
fn mac_export_converts_into_windows_mappings() {
    let parsed = parse_import(mac_file_json().to_string().as_bytes()).expect("valid mac file");
    assert_eq!(parsed.adoption.gain_db, Some(12.0));
    assert_eq!(
        parsed.adoption.application_language,
        Some(AppLanguage::SimplifiedChinese)
    );
    assert_eq!(parsed.adoption.open_window_at_launch, Some(false));
    assert_eq!(parsed.adoption.check_prerelease_updates, Some(true));

    let notice_codes: Vec<_> = parsed.notices.iter().map(|notice| notice.code).collect();
    assert!(notice_codes.contains(&NOTICE_AUDIO_DEVICE));
    assert!(notice_codes.contains(&NOTICE_CUSTOM_APPLICATIONS));
    assert!(notice_codes.contains(&NOTICE_VOICE_KEY_SETTINGS));
    assert!(notice_codes.contains(&NOTICE_UNSUPPORTED_ACTIONS));

    let ImportedMappings::Converted(mappings) = parsed.mappings else {
        panic!("mac file must convert");
    };
    let actions = |button: RemoteButton| mappings.actions.get(&button).cloned().unwrap_or_default();
    assert_eq!(
        actions(RemoteButton::Back).single,
        shortcut_action(&[KeyCode::Backspace])
    );
    assert_eq!(
        actions(RemoteButton::Ok).single,
        shortcut_action(&[KeyCode::Enter])
    );
    assert_eq!(
        actions(RemoteButton::Ok).double,
        shortcut_action(&[KeyCode::Control, KeyCode::F])
    );
    assert_eq!(
        actions(RemoteButton::Ok).long,
        ButtonAction::OpenApp {
            target: "chrome".to_owned()
        }
    );
    // tv 的单击 = appSwitcher；双击槽位里的显式 disabled 保持默认。
    assert_eq!(actions(RemoteButton::Tv).single, ButtonAction::AppSwitcher);
    assert_eq!(actions(RemoteButton::Tv).double, ButtonAction::Disabled);
    assert_eq!(
        actions(RemoteButton::Menu).single,
        shortcut_action(&[KeyCode::Apps])
    );
    assert_eq!(
        actions(RemoteButton::Left).single,
        shortcut_action(&[KeyCode::Control, KeyCode::C])
    );
    assert_eq!(
        actions(RemoteButton::Right).single,
        shortcut_action(&[KeyCode::Control, KeyCode::Shift, KeyCode::S])
    );
    assert_eq!(
        actions(RemoteButton::Up).single,
        ButtonAction::OpenApp {
            target: "wechat".to_owned()
        }
    );
    assert!(!mappings.actions.contains_key(&RemoteButton::Down));
    assert_eq!(
        actions(RemoteButton::VolumeMute).single,
        shortcut_action(&[KeyCode::VolumeMute])
    );
    assert_eq!(
        actions(RemoteButton::Home).single,
        shortcut_action(&[KeyCode::LeftWindows, KeyCode::D])
    );
}

#[test]
fn mac_import_maps_chromecast_buttons() {
    let mut value = mac_file_json();
    value["buttonBindings"] = json!({
        "youtube": "escape",
        "netflix": "returnKey",
        "input": "openChrome"
    });
    value["buttonShortcuts"] = json!({});
    value["secondaryButtonBindings"] = json!({});
    let parsed = parse_import(value.to_string().as_bytes()).expect("mac chromecast file");
    let ImportedMappings::Converted(mappings) = parsed.mappings else {
        panic!("mac chromecast file must convert");
    };
    let actions = |button: RemoteButton| mappings.actions.get(&button).cloned().unwrap_or_default();
    assert_eq!(
        actions(RemoteButton::Youtube).single,
        shortcut_action(&[KeyCode::Escape])
    );
    assert_eq!(
        actions(RemoteButton::Netflix).single,
        shortcut_action(&[KeyCode::Enter])
    );
    assert_eq!(
        actions(RemoteButton::Input).single,
        ButtonAction::OpenApp {
            target: "chrome".to_owned()
        }
    );
}

#[test]
fn legacy_windows_file_still_parses_as_legacy_mappings() {
    let legacy = json!({
        "formatVersion": 1,
        "buttonMappings": {
            "schemaVersion": 8,
            "enabled": true,
            "replace": ["back"],
            "actions": {
                "back": {
                    "single": { "type": "shortcut", "chord": { "keys": ["escape"] } },
                    "double": { "type": "disabled" },
                    "long": { "type": "disabled" }
                }
            }
        }
    });
    let parsed = parse_import(legacy.to_string().as_bytes()).expect("legacy import");
    assert!(parsed.notices.is_empty());
    assert_eq!(parsed.adoption.gain_db, None);
    assert_eq!(parsed.adoption.application_language, None);
    let ImportedMappings::Legacy(mappings) = parsed.mappings else {
        panic!("legacy file must not be converted");
    };
    assert_eq!(
        mappings.actions[&RemoteButton::Back].single,
        shortcut_action(&[KeyCode::Escape])
    );
    assert!(mappings.replace.contains(&RemoteButton::Back));
}

#[test]
fn document_level_failures_reject_the_whole_file() {
    let unsupported = json!({
        "formatVersion": 2,
        "gainDB": 10.0,
        "selectedAudioDeviceUID": "",
        "customMappingEnabled": true,
        "buttonBindings": {},
        "buttonShortcuts": {},
        "secondaryButtonBindings": {},
        "applicationLanguage": "system",
        "showDockIcon": true
    });
    assert_eq!(
        parse_import(unsupported.to_string().as_bytes()).unwrap_err(),
        PersonalizedConfigurationError::UnsupportedVersion
    );

    let mut invalid_gain = mac_file_json();
    invalid_gain["gainDB"] = json!(30.0);
    assert_eq!(
        parse_import(invalid_gain.to_string().as_bytes()).unwrap_err(),
        PersonalizedConfigurationError::InvalidFile
    );

    let mut invalid_language = mac_file_json();
    invalid_language["applicationLanguage"] = json!("fr");
    assert_eq!(
        parse_import(invalid_language.to_string().as_bytes()).unwrap_err(),
        PersonalizedConfigurationError::InvalidFile
    );

    assert_eq!(
        parse_import(b"not json").unwrap_err(),
        PersonalizedConfigurationError::InvalidFile
    );
}

#[test]
fn export_round_trips_through_the_mac_core() {
    let mut mappings = ButtonMappings::default();
    mappings.actions.insert(
        RemoteButton::Ok,
        ButtonActions {
            single: shortcut_action(&[KeyCode::Control, KeyCode::C]),
            double: ButtonAction::OpenApp {
                target: "claude".to_owned(),
            },
            long: shortcut_action(&[KeyCode::MediaPlayPause]),
            ..ButtonActions::default()
        },
    );
    mappings.actions.insert(
        RemoteButton::Menu,
        ButtonActions {
            single: ButtonAction::Scroll {
                direction: ScrollDirection::Down,
                steps: 20,
            },
            ..ButtonActions::default()
        },
    );

    let exported = build_export(&sample_settings(), &mappings).file;
    let mut value = serde_json::to_value(&exported).unwrap();
    // 去掉 Windows 原样映射，强制走 Mac 核心转换路径。
    value.as_object_mut().unwrap().remove("buttonMappings");
    let parsed = parse_import(value.to_string().as_bytes()).unwrap();
    let ImportedMappings::Converted(round_tripped) = parsed.mappings else {
        panic!("converted");
    };
    assert_eq!(round_tripped.actions, mappings.actions);
}

#[test]
fn mac_file_with_mapping_switch_off_skips_bindings() {
    let mut value = mac_file_json();
    value["customMappingEnabled"] = json!(false);
    let parsed = parse_import(value.to_string().as_bytes()).unwrap();
    assert!(parsed
        .notices
        .iter()
        .any(|notice| notice.code == NOTICE_MAPPINGS_DISABLED));
    let ImportedMappings::Converted(mappings) = parsed.mappings else {
        panic!("converted");
    };
    assert!(mappings.actions.is_empty());
}

#[test]
fn oversized_audio_endpoint_is_ignored() {
    let mut value = mac_file_json();
    value["windows"] = json!({
        "audioEndpointId": "x".repeat(600),
        "audioEndpointName": "Speaker"
    });
    let parsed = parse_import(value.to_string().as_bytes()).unwrap();
    assert!(
        parsed.adoption.audio_endpoint.is_none(),
        "too-long id ignored"
    );

    let mut ok_value = mac_file_json();
    ok_value["windows"] = json!({
        "audioEndpointId": "{0.0.0.00000000}.{7b2beeda-f591-466a-84b9-f25b93d9267e}",
        "audioEndpointName": "CABLE In 16ch"
    });
    let parsed = parse_import(ok_value.to_string().as_bytes()).unwrap();
    assert_eq!(
        parsed.adoption.audio_endpoint,
        Some((
            "{0.0.0.00000000}.{7b2beeda-f591-466a-84b9-f25b93d9267e}".to_owned(),
            "CABLE In 16ch".to_owned()
        ))
    );
}

#[test]
fn device_button_mappings_export_round_trips_and_parses_leniently() {
    let mut active = ButtonMappings::default();
    active.actions.insert(
        RemoteButton::Youtube,
        ButtonActions {
            single: shortcut_action(&[KeyCode::Escape]),
            ..ButtonActions::default()
        },
    );
    let mut devices = BTreeMap::new();
    devices.insert("47545145a82a".to_owned(), active.clone());
    devices.insert("c05d39c2d9db".to_owned(), ButtonMappings::default());

    let outcome = build_export_with_devices(&sample_settings(), &active, &devices);
    let value = serde_json::to_value(&outcome.file).unwrap();
    assert!(value["deviceButtonMappings"]["47545145a82a"]["actions"]
        .get("youtube")
        .is_some());
    assert!(value["deviceButtonMappings"].get("c05d39c2d9db").is_some());
    let parsed = parse_import(value.to_string().as_bytes()).unwrap();
    assert_eq!(parsed.device_mappings.len(), 2);
    assert!(parsed.device_mappings["47545145a82a"]
        .actions
        .contains_key(&RemoteButton::Youtube));

    // 旧格式（没有按设备表）保持省略该字段。
    let legacy_shape =
        serde_json::to_value(build_export(&sample_settings(), &active).file).unwrap();
    assert!(legacy_shape.get("deviceButtonMappings").is_none());

    // 坏 token / 单条坏映射只跳过该条；大小写 token 归一为小写。
    let mut malformed = value.clone();
    malformed["deviceButtonMappings"] = json!({
        "C05D39C2D9DB": { "schemaVersion": 9, "enabled": true, "actions": {} },
        "bad-token": { "schemaVersion": 9, "enabled": true, "actions": {} },
        "001122334455": "broken",
        "47545145a82a": 42
    });
    let parsed = parse_import(malformed.to_string().as_bytes()).unwrap();
    assert_eq!(
        parsed
            .device_mappings
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec!["c05d39c2d9db"]
    );
}

#[test]
fn hostile_inputs_never_panic() {
    // Crash red line: parsing is untrusted input; every payload must return
    // Ok or Err, never panic (no unwrap/index/overflow reachable from here).
    let payloads: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"\xff\xfe\x00\x7b".to_vec(),
        br#"{"formatVersion":-1}"#.to_vec(),
        br#"{"formatVersion":1.5}"#.to_vec(),
        br#"{"formatVersion":1}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":"loud","buttonMappings":{"actions":{}}}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":1e400}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"buttonMappings":{"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":[]}}}}}}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"buttonMappings":{"actions":{"back":{"single":{"type":"shortcut","chord":{"keys":["unknown_key","unknown_key"]}}}}}}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"buttonMappings":{"actions":{"back":"not-an-object"}},"applications":42,"focusProfiles":[],"scrollRegions":"x"}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"customMappingEnabled":true,"buttonBindings":{"back":"arrowUp"},"buttonShortcuts":{"back":"not-an-object"},"secondaryButtonBindings":{},"applicationLanguage":"system","showDockIcon":true}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"customMappingEnabled":true,"buttonBindings":{"back":5},"buttonShortcuts":{},"secondaryButtonBindings":{},"applicationLanguage":"en","showDockIcon":true}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"customMappingEnabled":true,"buttonBindings":{},"buttonShortcuts":{},"secondaryButtonBindings":{"ok":{"doubleClick":{"action":"customShortcut","shortcut":{"keyCode":9999,"modifierFlagsRawValue":1,"keyLabel":"x"}}}},"applicationLanguage":"system","showDockIcon":true}"#.to_vec(),
        br#"{"formatVersion":1,"gainDB":0,"windows":{"audioEndpointId":"\ud83d\ude00\ud83d\ude00","themePreference":["x"],"appIcon":{"a":1},"voiceInputTool":"future_tool"}}"#.to_vec(),
    ];
    for payload in payloads {
        let _ = parse_import(&payload);
    }
    // Deep nesting must be rejected by serde's recursion limit, not overflow the stack.
    let deep = format!(
        "{{\"formatVersion\":1,\"customApplicationProfiles\":{}null{}}}",
        "[".repeat(200),
        "]".repeat(200)
    );
    let _ = parse_import(deep.as_bytes());
    let long = format!(
        "{{\"formatVersion\":1,\"windows\":{{\"audioEndpointName\":\"{}\"}}}}",
        "n".repeat(900_000)
    );
    let _ = parse_import(long.as_bytes());
}

#[test]
fn transcript_allowlist_round_trips_and_old_backups_default_to_empty() {
    let entry = AllowedTranscriptApplication {
        identity_hash: "c73816817bc021f7".to_owned(),
        name: "记事本".to_owned(),
        application_key: "Notepad-c73816817bc021f7".to_owned(),
        identity_hashes: vec!["c73816817bc021f7".to_owned()],
        aumid: None,
    };
    let mut settings = sample_settings();
    settings.local_transcript_history_enabled = true;
    settings.local_transcript_allowed_applications = vec![entry.clone()];
    let exported = build_export(&settings, &ButtonMappings::default()).file;
    let value = serde_json::to_value(&exported).unwrap();
    assert_eq!(
        value["windows"]["localTranscriptAllowedApplications"][0]["identityHash"],
        json!("c73816817bc021f7")
    );
    assert_eq!(
        value["windows"]["localTranscriptAllowedApplications"][0]["applicationKey"],
        json!("Notepad-c73816817bc021f7")
    );
    let parsed = parse_import(value.to_string().as_bytes()).unwrap();
    assert_eq!(
        parsed.adoption.local_transcript_allowed_applications,
        Some(vec![entry])
    );

    // 旧备份没有允许列表字段：按空列表处理（默认拒绝，对齐 Mac）。
    let mut legacy = mac_file_json();
    legacy["windows"] = json!({
        "localTranscriptHistoryEnabled": true,
        "localOriginalAudioRecordingEnabled": true
    });
    let parsed = parse_import(legacy.to_string().as_bytes()).unwrap();
    assert_eq!(
        parsed.adoption.local_transcript_allowed_applications,
        Some(Vec::new())
    );

    // 允许列表里混入坏条目时逐条丢弃，不拖垮整份配置导入。
    let mut malformed = mac_file_json();
    malformed["windows"] = json!({
        "localTranscriptHistoryEnabled": true,
        "localTranscriptAllowedApplications": [
            {
                "identityHash": "c73816817bc021f7",
                "name": "记事本",
                "applicationKey": "Notepad-c73816817bc021f7"
            },
            {
                "identityHash": "d73816817bc021f7",
                "name": "坏字段",
                "applicationKey": "Broken-d73816817bc021f7",
                "identityHashes": "not-an-array"
            },
            "junk"
        ]
    });
    let parsed = parse_import(malformed.to_string().as_bytes()).expect("lenient allowlist");
    let allowlist = parsed
        .adoption
        .local_transcript_allowed_applications
        .expect("allowlist present");
    assert_eq!(allowlist.len(), 1);
    assert_eq!(allowlist[0].name, "记事本");
}
