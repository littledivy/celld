// Deterministic coverage for the bucket backend seam
// (wiki/designs/gcs-support.md): spec parsing and backend selection,
// the gs://-with-S3-options rejections, and the CAS token dialect. This
// file is included inside `celld::bucket` through the
// CELLD_CONFORMANCE_BUCKET_TESTS slot, so it reaches the module's
// private items directly. What it deliberately does not cover: whether
// a real provider maps precondition failures to Ok(None) — that is the
// env-gated live test's job, and a mock cannot answer it. Nor does it
// cover how `probe_cas_steps` classifies a store: the black-box suite
// drives that through the real binary, against a fixture that can be
// told to ignore or mishandle a precondition.

use super::{split_spec, Bucket, StaticCredentials, StorageBackend};
use object_store::gcp::GoogleCloudStorageBuilder;

/// A GCS builder that reads no `GOOGLE_*` environment and disables
/// OAuth, so the tests below hold under any ambient Google env (a
/// GOOGLE_APPLICATION_CREDENTIALS naming a missing file breaks
/// `from_env()`-derived builders at `build()`). Not fully hermetic:
/// `build()` still consults the well-known ADC file under HOME when it
/// exists, the same as production construction does.
fn google_env_independent_builder() -> GoogleCloudStorageBuilder {
    GoogleCloudStorageBuilder::new().with_service_account_key(
        r#"{"private_key": "", "private_key_id": "", "client_email": "", "disable_oauth": true}"#,
    )
}

#[test]
fn spec_parsing_selects_the_backend_and_normalizes_the_prefix() {
    for (spec, backend, name, prefix) in [
        // Bare and s3:// specs stay S3-compatible.
        ("bucket", StorageBackend::S3, "bucket", ""),
        ("s3://bucket", StorageBackend::S3, "bucket", ""),
        ("s3://bucket/pre", StorageBackend::S3, "bucket", "pre/"),
        // gs:// selects the generation dialect.
        ("gs://bucket", StorageBackend::Gcs, "bucket", ""),
        ("gs://bucket/pre", StorageBackend::Gcs, "bucket", "pre/"),
        // Prefixes normalize the same way for both dialects.
        (
            "gs://bucket/a//b/",
            StorageBackend::Gcs,
            "bucket",
            "a/b/",
        ),
        ("s3://bucket/a//b/", StorageBackend::S3, "bucket", "a/b/"),
    ] {
        let (got_backend, got_name, got_prefix) = split_spec(spec);
        assert_eq!(got_backend, backend, "backend for {spec:?}");
        assert_eq!(got_name, name, "name for {spec:?}");
        assert_eq!(got_prefix, prefix, "prefix for {spec:?}");
    }
}

#[test]
fn open_binds_the_gs_scheme_and_prefix() {
    let bucket = Bucket::open_with_gcs_builder(
        "gs://name/pre",
        None,
        "unused-region",
        None,
        Some("test"),
        google_env_independent_builder(),
    )
    .expect("open gs bucket");
    assert_eq!(bucket.backend(), StorageBackend::Gcs);
    assert_eq!(bucket.scheme(), "gs");
    assert_eq!(bucket.name, "name");
    assert_eq!(bucket.prefix, "pre/");
}

#[test]
fn gs_refuses_s3_endpoint_and_s3_static_credentials() {
    // The S3 dialect cannot fence on GCS (no If-Match on PUT), so mixed
    // configuration must fail at startup, not be reinterpreted.
    let error = Bucket::open_with_gcs_builder(
        "gs://name",
        Some("https://minio.local:9000"),
        "auto",
        None,
        None,
        google_env_independent_builder(),
    )
    .err()
    .expect("gs + endpoint must refuse");
    assert!(
        error.to_string().contains("endpoint"),
        "error names the endpoint: {error:#}"
    );

    let credentials = StaticCredentials {
        access_key_id: "AKIA".into(),
        secret_access_key: "secret".into(),
        session_token: None,
    };
    let error = Bucket::open_with_gcs_builder(
        "gs://name",
        None,
        "auto",
        Some(credentials),
        None,
        google_env_independent_builder(),
    )
    .err()
    .expect("gs + static credentials must refuse");
    assert!(
        error.to_string().contains("credentials"),
        "error names the credentials: {error:#}"
    );
}

#[test]
fn the_token_dialect_extracts_the_right_field_and_refuses_absence() {
    let etag = || Some("\"etag-1\"".to_string());
    let generation = || Some("1754868000000000".to_string());

    // S3 tokens are etags; the generation is ignored.
    let token = StorageBackend::S3.token(etag(), generation()).unwrap();
    assert_eq!(token, "\"etag-1\"");
    // GCS tokens are generations; the etag is ignored, because GCS
    // ignores etags on writes and a stored etag could never fence.
    let token = StorageBackend::Gcs.token(etag(), generation()).unwrap();
    assert_eq!(token, "1754868000000000");

    // A missing or empty backend-specific token is an error even when
    // the other dialect's field is present — never an empty token a
    // later conditional write would send as a real precondition.
    assert!(StorageBackend::S3.token(None, generation()).is_err());
    assert!(StorageBackend::S3.token(Some(String::new()), generation()).is_err());
    assert!(StorageBackend::Gcs.token(etag(), None).is_err());
    assert!(StorageBackend::Gcs.token(etag(), Some(String::new())).is_err());
}

#[test]
fn the_update_precondition_carries_the_token_in_the_dialect_field() {
    let update = StorageBackend::S3.update("\"etag-1\"");
    assert_eq!(update.e_tag.as_deref(), Some("\"etag-1\""));
    assert_eq!(update.version, None, "S3 must not send a version");

    let update = StorageBackend::Gcs.update("1754868000000000");
    assert_eq!(update.version.as_deref(), Some("1754868000000000"));
    assert_eq!(
        update.e_tag, None,
        "GCS must not send an etag — object_store would refuse the update without a version"
    );
}

#[test]
fn the_replica_store_builds_for_a_gs_bucket() {
    super::gcs_replica_store_with_builder(google_env_independent_builder(), "name")
        .expect("build gs replica store");
}
