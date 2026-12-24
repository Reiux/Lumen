//! Integration test running CLI upload against a Wiremock mock server with 3 files.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::tempdir;
use prost::Message;
use wiremock::{MockServer, Mock, ResponseTemplate};
use wiremock::matchers::{method, path, query_param};

use lumen_core::config::ConfigManager;
use lumen_core::proto::lumen::*;

fn helper_commit_token_bytes() -> Vec<u8> {
    let t = CommitToken {
        field1: 2,
        field2: b"opaque-cli-scotty-token".to_vec(),
    };
    let mut b = Vec::new();
    t.encode(&mut b).unwrap();
    b
}

fn helper_commit_response_bytes(media_key: &str) -> Vec<u8> {
    let resp = CommitUploadResponse {
        field1: Some(commit_upload_response::Field1Type {
            field1: None,
            field2: 0,
            field3: Some(commit_upload_response::field1_type::Field3Type {
                media_key: media_key.to_string(),
                ..Default::default()
            }),
        }),
        ..Default::default()
    };
    let mut b = Vec::new();
    resp.encode(&mut b).unwrap();
    b
}

fn helper_empty_remote_matches_bytes() -> Vec<u8> {
    let m = RemoteMatches { field1: None };
    let mut b = Vec::new();
    m.encode(&mut b).unwrap();
    b
}

fn create_sample_file(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
    let p = dir.join(name);
    fs::write(&p, content).unwrap();
    p
}

#[tokio::test]
async fn test_cli_upload_sample_directory_3_files() {
    let mock_server = MockServer::start().await;
    let base_url = mock_server.uri();

    let dir = tempdir().unwrap();
    let photos_dir = dir.path().join("upload_folder");
    fs::create_dir_all(&photos_dir).unwrap();

    let _p1 = create_sample_file(&photos_dir, "pic1.jpg", b"image data 111");
    let _p2 = create_sample_file(&photos_dir, "pic2.jpg", b"image data 222");
    let _p3 = create_sample_file(&photos_dir, "pic3.jpg", b"image data 333");

    let cfg_path = dir.path().join("lumen.config");
    let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path.clone()));
    cfg_mgr.save_credential("cli-user@example.com", "androidId=99999&Email=cli-user@example.com&Token=cli_oauth_token").unwrap();

    // 1. Mock /auth
    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Auth=cli_bearer_token\nExpiry=3600\n"))
        .mount(&mock_server)
        .await;

    // 2. Mock HashCheck
    Mock::given(method("POST"))
        .and(path("/5084965799730810217"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_empty_remote_matches_bytes()))
        .mount(&mock_server)
        .await;

    // 3. Mock GetUploadToken
    Mock::given(method("POST"))
        .and(path("/data/upload/uploadmedia/interactive"))
        .respond_with(ResponseTemplate::new(200).insert_header("X-GUploader-UploadID", "cli_session_123"))
        .mount(&mock_server)
        .await;

    // 4. Mock Scotty stream PUT
    Mock::given(method("PUT"))
        .and(path("/data/upload/uploadmedia/interactive"))
        .and(query_param("upload_id", "cli_session_123"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_commit_token_bytes()))
        .mount(&mock_server)
        .await;

    // 5. Mock Commit
    Mock::given(method("POST"))
        .and(path("/16538846908252377752"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_commit_response_bytes("uploaded_cli_key")))
        .mount(&mock_server)
        .await;

    // Execute upload logic
    let upload_args = lumen_cli::UploadArgs {
        paths: vec![photos_dir],
        recursive: None,
        force_upload: None,
        saver: None,
        threads: Some(1),
        use_quota: None,
        album: None,
        album_auto: false,
        pair_live_photos: None,
        skip_incomplete_live_photos: None,
        update_existing_photos_to_live: None,
        ignore_apple_metadata: false,
        delete_from_host: None,
        trash: false,
        permanent_delete: false,
        disable_unsupported_files_filter: None,
        set_date_from_filename: None,
        timestamp_source: None,
        exclude_pattern: None,
        speed_limit: None,
        account: Some("cli-user@example.com".to_string()),
        endpoint_base: Some(base_url),
        dry_run: false,
        json: false,
    };

    let result = lumen_cli::handle_upload(upload_args, cfg_mgr, &cfg_path).await;
    assert!(result.is_ok(), "CLI upload of 3 files must succeed: {:?}", result.err());
}

#[tokio::test]
async fn test_cli_binary_json_stdout_purity() {
    use std::process::Command;

    let mock_server = MockServer::start().await;
    let base_url = mock_server.uri();

    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Auth=json_bearer\nExpiry=3600\n"))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(path("/5084965799730810217"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_empty_remote_matches_bytes()))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let photos_dir = dir.path().join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    create_sample_file(&photos_dir, "IMG_20260102_030405.jpg", b"sample bytes");

    let cfg_path = dir.path().join("lumen.config");
    let cfg_yaml = r#"account:
  credentials:
    - "androidId=99999&Email=json-user%40example.com&Token=aas_et%2Fsecret_tok_123"
  selected: "json-user@example.com"
preferences: {}
"#;
    fs::write(&cfg_path, cfg_yaml).unwrap();

    let bin = env!("CARGO_BIN_EXE_lumen-cli");

    // 1. creds list --json
    let creds_out = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["creds", "list", "--json"])
        .output()
        .unwrap();
    assert!(creds_out.status.success(), "creds list --json failed: {}", String::from_utf8_lossy(&creds_out.stderr));
    let creds_stdout = String::from_utf8(creds_out.stdout).unwrap();
    assert!(!creds_stdout.contains("secret_tok_123"));
    let creds_json: serde_json::Value = serde_json::from_str(&creds_stdout).expect("creds list --json must emit pure JSON");
    assert_eq!(creds_json["selected"], "json-user@example.com");
    assert_eq!(creds_json["accounts"][0]["email"], "json-user@example.com");
    assert_eq!(creds_json["accounts"][0]["selected"], true);

    // 2. doctor --json
    let doc_out = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    assert!(doc_out.status.success(), "doctor --json failed: {}", String::from_utf8_lossy(&doc_out.stderr));
    let doc_stdout = String::from_utf8(doc_out.stdout).unwrap();
    assert!(!doc_stdout.contains("secret_tok_123"));
    let doc_json: serde_json::Value = serde_json::from_str(&doc_stdout).expect("doctor --json must emit pure JSON");
    assert!(doc_json["checks"].as_array().is_some());

    // 3. albums list --json
    let albums_out = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["albums", "list", "--json"])
        .output()
        .unwrap();
    assert!(albums_out.status.success(), "albums list --json failed: {}", String::from_utf8_lossy(&albums_out.stderr));
    let albums_stdout = String::from_utf8(albums_out.stdout).unwrap();
    let albums_json: serde_json::Value = serde_json::from_str(&albums_stdout).expect("albums list --json must emit pure JSON");
    assert_eq!(albums_json["account"], "json-user@example.com");
    assert!(albums_json["tracked"].is_array());
    assert!(albums_json["remote"].is_null());

    // 4. upload --dry-run --json --timestamp-source filename_only
    let up_out = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .arg("upload")
        .arg(&photos_dir)
        .args([
            "--dry-run",
            "--json",
            "--timestamp-source",
            "filename_only",
            "--endpoint-base",
            &base_url,
        ])
        .output()
        .unwrap();
    assert!(up_out.status.success(), "upload --dry-run --json failed: {}", String::from_utf8_lossy(&up_out.stderr));
    let up_stdout = String::from_utf8(up_out.stdout).unwrap();
    let up_json: serde_json::Value = serde_json::from_str(&up_stdout).expect("upload --json must emit pure JSON");
    assert_eq!(up_json["account"], "json-user@example.com");
    assert_eq!(up_json["dryRun"], true);
    assert_eq!(up_json["uploaded"], 1);
    assert_eq!(up_json["skipped"], 0);
    assert_eq!(up_json["failed"], 0);
    assert_eq!(up_json["results"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn test_cli_upload_rejects_invalid_exclude_pattern() {
    let dir = tempdir().unwrap();
    let photos_dir = dir.path().join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    create_sample_file(&photos_dir, "pic1.jpg", b"image data");

    let cfg_path = dir.path().join("lumen.config");
    let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path.clone()));
    cfg_mgr
        .save_credential(
            "cli-user@example.com",
            "androidId=99999&Email=cli-user@example.com&Token=cli_oauth_token",
        )
        .unwrap();

    let upload_args = lumen_cli::UploadArgs {
        paths: vec![photos_dir],
        recursive: None,
        force_upload: None,
        saver: None,
        threads: Some(1),
        use_quota: None,
        album: None,
        album_auto: false,
        pair_live_photos: None,
        skip_incomplete_live_photos: None,
        update_existing_photos_to_live: None,
        ignore_apple_metadata: false,
        delete_from_host: None,
        trash: false,
        permanent_delete: false,
        disable_unsupported_files_filter: None,
        set_date_from_filename: None,
        timestamp_source: None,
        exclude_pattern: Some("[invalid".to_string()),
        speed_limit: None,
        account: Some("cli-user@example.com".to_string()),
        endpoint_base: None,
        dry_run: true,
        json: true,
    };

    let err = lumen_cli::handle_upload(upload_args, cfg_mgr, &cfg_path)
        .await
        .expect_err("invalid exclude regex must fail fast");
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("exclude") || msg.contains("regex") || msg.contains("regular expression"),
        "unexpected error message: {}",
        err
    );
}

#[tokio::test]
async fn test_cli_upload_album_attach_failure_records_failed_backup_items() {
    use lumen_core::config::determine_hash_cache_path;
    use lumen_core::history::{BackupHistory, HistoryQuery};

    let mock_server = MockServer::start().await;
    let base_url = mock_server.uri();

    let dir = tempdir().unwrap();
    let photos_dir = dir.path().join("upload_album_fail");
    fs::create_dir_all(&photos_dir).unwrap();
    create_sample_file(&photos_dir, "pic1.jpg", b"image data album fail");

    let cfg_path = dir.path().join("lumen.config");
    let cfg_mgr = Arc::new(ConfigManager::new_with_mock_keyring(cfg_path.clone()));
    cfg_mgr
        .save_credential(
            "cli-user@example.com",
            "androidId=99999&Email=cli-user@example.com&Token=cli_oauth_token",
        )
        .unwrap();

    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Auth=cli_bearer_token\nExpiry=3600\n"))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/5084965799730810217"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_empty_remote_matches_bytes()))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/data/upload/uploadmedia/interactive"))
        .respond_with(ResponseTemplate::new(200).insert_header("X-GUploader-UploadID", "cli_album_fail_1"))
        .mount(&mock_server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/data/upload/uploadmedia/interactive"))
        .and(query_param("upload_id", "cli_album_fail_1"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_commit_token_bytes()))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/16538846908252377752"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_commit_response_bytes("uploaded_album_fail_key")))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/8386163679468898444"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal album failure"))
        .mount(&mock_server)
        .await;

    let upload_args = lumen_cli::UploadArgs {
        paths: vec![photos_dir],
        recursive: None,
        force_upload: None,
        saver: None,
        threads: Some(1),
        use_quota: None,
        album: Some("BrokenAlbum".to_string()),
        album_auto: false,
        pair_live_photos: None,
        skip_incomplete_live_photos: None,
        update_existing_photos_to_live: None,
        ignore_apple_metadata: false,
        delete_from_host: None,
        trash: false,
        permanent_delete: false,
        disable_unsupported_files_filter: None,
        set_date_from_filename: None,
        timestamp_source: None,
        exclude_pattern: None,
        speed_limit: None,
        account: Some("cli-user@example.com".to_string()),
        endpoint_base: Some(base_url),
        dry_run: false,
        json: true,
    };

    let res = lumen_cli::handle_upload(upload_args, cfg_mgr, &cfg_path).await;
    assert!(res.is_err(), "upload with failing album attachment must return Err");

    let hist = BackupHistory::open(&determine_hash_cache_path(dir.path())).unwrap();
    let page = hist
        .query_runs(&HistoryQuery {
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.runs.len(), 1);
    let run = &page.runs[0];
    assert_eq!(run.failed_count, 1);
    assert_eq!(run.uploaded_count, 0);

    let failed_items = hist.get_failed_items_for_run(&run.id).unwrap();
    assert_eq!(
        failed_items.len(),
        1,
        "backup_items must record album attachment failure with FAILED status"
    );
    assert_eq!(failed_items[0].status, "FAILED");
    assert!(
        failed_items[0].error_message.contains("Album error"),
        "expected album error message, got: {}",
        failed_items[0].error_message
    );
}

#[tokio::test]
async fn test_cli_upload_trash_and_permanent_delete_flags() {
    use std::process::Command;

    let mock_server = MockServer::start().await;
    let base_url = mock_server.uri();

    Mock::given(method("POST"))
        .and(path("/auth"))
        .respond_with(ResponseTemplate::new(200).set_body_string("Auth=del_bearer\nExpiry=3600\n"))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/5084965799730810217"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_empty_remote_matches_bytes()))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/data/upload/uploadmedia/interactive"))
        .respond_with(ResponseTemplate::new(200).insert_header("X-GUploader-UploadID", "cli_del_1"))
        .mount(&mock_server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/data/upload/uploadmedia/interactive"))
        .and(query_param("upload_id", "cli_del_1"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_commit_token_bytes()))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/16538846908252377752"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(helper_commit_response_bytes("del_key_1")))
        .mount(&mock_server)
        .await;

    let dir = tempdir().unwrap();
    let photos_dir = dir.path().join("photos");
    fs::create_dir_all(&photos_dir).unwrap();
    let pic = create_sample_file(&photos_dir, "keep_or_delete.jpg", b"sample delete bytes");

    let cfg_path = dir.path().join("lumen.config");
    let cfg_yaml = r#"account:
  credentials:
    - "androidId=99999&Email=del-user%40example.com&Token=aas_et%2Fsecret_tok_123"
  selected: "del-user@example.com"
preferences:
  trash_on_delete: true
"#;
    fs::write(&cfg_path, cfg_yaml).unwrap();

    let bin = env!("CARGO_BIN_EXE_lumen-cli");

    // 1. Conflicting flags must be rejected by clap.
    let conflict = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .arg("upload")
        .arg(&photos_dir)
        .args(["--trash", "--permanent-delete", "--dry-run"])
        .output()
        .unwrap();
    assert!(!conflict.status.success(), "--trash and --permanent-delete must conflict");

    // 2. --trash without --delete-from-host must succeed in dry-run and never delete.
    let trash_dry = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .arg("upload")
        .arg(&photos_dir)
        .args([
            "--trash",
            "--delete-from-host",
            "--dry-run",
            "--endpoint-base",
            &base_url,
        ])
        .output()
        .unwrap();
    assert!(
        trash_dry.status.success(),
        "--trash --dry-run failed: {}",
        String::from_utf8_lossy(&trash_dry.stderr)
    );
    let trash_dry_stdout = String::from_utf8_lossy(&trash_dry.stdout);
    assert!(
        trash_dry_stdout.to_lowercase().contains("trash"),
        "dry-run with --trash should mention Trash, got: {}",
        trash_dry_stdout
    );
    assert!(pic.exists());

    // 3. --permanent-delete --delete-from-host --dry-run clarifies permanent deletion.
    let perm_dry = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .arg("upload")
        .arg(&photos_dir)
        .args([
            "--permanent-delete",
            "--delete-from-host",
            "--dry-run",
            "--endpoint-base",
            &base_url,
        ])
        .output()
        .unwrap();
    assert!(
        perm_dry.status.success(),
        "--permanent-delete --dry-run failed: {}",
        String::from_utf8_lossy(&perm_dry.stderr)
    );
    let perm_dry_stdout = String::from_utf8_lossy(&perm_dry.stdout);
    assert!(
        perm_dry_stdout.to_lowercase().contains("permanently"),
        "dry-run with --permanent-delete should mention permanent deletion, got: {}",
        perm_dry_stdout
    );
    assert!(pic.exists());

    // 4. --trash with --delete-from-host=false must NOT delete.
    let no_del = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .arg("upload")
        .arg(&photos_dir)
        .args([
            "--trash",
            "--delete-from-host=false",
            "--endpoint-base",
            &base_url,
        ])
        .output()
        .unwrap();
    assert!(
        no_del.status.success(),
        "--trash --delete-from-host=false failed: {}",
        String::from_utf8_lossy(&no_del.stderr)
    );
    assert!(pic.exists(), "file must remain when delete_from_host=false");

    // 5. --permanent-delete --delete-from-host removes the local file even when config prefers Trash.
    let perm_real = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .arg("upload")
        .arg(&photos_dir)
        .args([
            "--permanent-delete",
            "--delete-from-host",
            "--force",
            "--endpoint-base",
            &base_url,
        ])
        .output()
        .unwrap();
    assert!(
        perm_real.status.success(),
        "--permanent-delete --delete-from-host failed: {}",
        String::from_utf8_lossy(&perm_real.stderr)
    );
    assert!(!pic.exists(), "file must be permanently deleted when --permanent-delete is passed");
}

#[test]
fn test_cli_creds_add_rejects_positional_secret_and_supports_stdin() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let dir = tempdir().unwrap();
    let cfg_path = dir.path().join("lumen.config");
    let bin = env!("CARGO_BIN_EXE_lumen-cli");

    // 1. Raw positional secret without --unsafe-allow-cli-arg must be rejected without echoing it.
    let secret = "super_secret_argv_sentinel_xyz";
    let rejected = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["creds", "add", secret])
        .output()
        .unwrap();
    assert!(!rejected.status.success(), "positional credential must be rejected by default");
    let err = String::from_utf8_lossy(&rejected.stderr);
    let err_lower = err.to_lowercase();
    assert!(
        err_lower.contains("argv") && err_lower.contains("history") && err_lower.contains("stdin"),
        "error should explain argv/history exposure and stdin alternative, got: {err}"
    );
    assert!(
        !err.contains(secret),
        "error message must never echo the supplied secret: {err}"
    );
    assert!(
        err.contains("lumen-cli creds add -"),
        "error message should suggest piped stdin usage, got: {err}"
    );

    // 2. Passing '-' reads credential from piped stdin.
    let mut dash_child = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["creds", "add", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    dash_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Email=unknown@example.com&Token=dummy123\n")
        .unwrap();
    let dash_out = dash_child.wait_with_output().unwrap();
    let dash_err = String::from_utf8_lossy(&dash_out.stderr);
    assert!(
        dash_err.contains("Valid Google account Email is required"),
        "expected '-' to read stdin and reach auth validation, got: {dash_err}"
    );

    // 3. Omitting credential reads from piped stdin when non-interactive.
    let mut omitted_child = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["creds", "add"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    omitted_child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"Email=unknown@example.com&Token=dummy123\n")
        .unwrap();
    let omitted_out = omitted_child.wait_with_output().unwrap();
    let omitted_err = String::from_utf8_lossy(&omitted_out.stderr);
    assert!(
        omitted_err.contains("Valid Google account Email is required"),
        "expected omitted credential to read stdin and reach auth validation, got: {omitted_err}"
    );

    // 4. --unsafe-allow-cli-arg explicitly opts into positional credential.
    let opt_in = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args([
            "creds",
            "add",
            "--unsafe-allow-cli-arg",
            "Email=unknown@example.com&Token=dummy123",
        ])
        .output()
        .unwrap();
    let opt_in_err = String::from_utf8_lossy(&opt_in.stderr);
    assert!(
        opt_in_err.contains("Valid Google account Email is required"),
        "expected --unsafe-allow-cli-arg to reach auth validation, got: {opt_in_err}"
    );

    // 5. Empty creds list must not instruct users to run `creds add <token>`.
    let list_out = Command::new(bin)
        .arg("--config")
        .arg(&cfg_path)
        .args(["creds", "list"])
        .output()
        .unwrap();
    assert!(list_out.status.success());
    let list_stdout = String::from_utf8_lossy(&list_out.stdout);
    assert!(
        !list_stdout.contains("<token>"),
        "creds list hint must not suggest positional <token>, got: {list_stdout}"
    );
}
