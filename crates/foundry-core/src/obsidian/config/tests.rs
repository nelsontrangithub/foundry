use super::*;

#[test]
fn vault_id_matches_the_registered_path_after_normalizing() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let registry = format!(
        r#"{{"vaults":{{"aaa":{{"path":"{}","ts":1}},"bbb":{{"path":"{}/","ts":2,"open":true}}}}}}"#,
        other.path().display(),
        dir.path().display()
    );
    assert_eq!(vault_id(&registry, dir.path()).as_deref(), Some("bbb"));
}

#[test]
fn missing_registry_entry_has_no_id() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(vault_id(r#"{"vaults":{}}"#, dir.path()), None);
    assert_eq!(vault_id("not json", dir.path()), None);
}

#[test]
fn always_update_links_reads_app_json_and_defaults_to_off() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(always_update_links(dir.path()), None);
    std::fs::create_dir(dir.path().join(".obsidian")).unwrap();
    let app = dir.path().join(".obsidian/app.json");
    std::fs::write(&app, "{}").unwrap();
    assert_eq!(always_update_links(dir.path()), Some(false));
    std::fs::write(&app, r#"{"alwaysUpdateLinks":true}"#).unwrap();
    assert_eq!(always_update_links(dir.path()), Some(true));
    std::fs::write(&app, "{").unwrap();
    assert_eq!(always_update_links(dir.path()), None);
}

#[test]
fn open_uri_percent_encodes_every_reserved_character() {
    assert_eq!(
        open_uri("0123456789abcdef", "Daily/Café & Notes #1 50%.md"),
        "obsidian://open?vault=0123456789abcdef&file=Daily%2FCaf%C3%A9%20%26%20Notes%20%231%2050%25.md"
    );
}

#[test]
fn identity_falls_back_to_the_folder_name() {
    let dir = tempfile::tempdir().unwrap();
    let name = dir
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();
    // The test machine's registry will not list a fresh tempdir.
    assert_eq!(identity(dir.path()), name);
}

#[test]
fn open_uri_names_the_nfc_path() {
    assert_eq!(
        open_uri("0123456789abcdef", "Cafe\u{301}.md"),
        "obsidian://open?vault=0123456789abcdef&file=Caf%C3%A9.md"
    );
}
