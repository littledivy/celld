// Deterministic coverage for the bucket backend seam
// (wiki/designs/gcs-support.md, wiki/designs/azure-support.md): spec
// parsing and backend selection, the gs://- and az://-with-foreign-option
// rejections, and the CAS token dialect. This file is included inside
// `celld::bucket` through the CELLD_CONFORMANCE_BUCKET_TESTS slot, so it
// reaches the module's private items directly. What it deliberately does
// not cover: whether a real provider maps precondition failures to
// Ok(None) — that is the env-gated live test's job, and a mock cannot
// answer it. Nor does it cover how `probe_cas_steps` classifies a store:
// the black-box suite drives that through the real binary, against a
// fixture that can ignore or mishandle a precondition.

use super::{split_spec, AzureEnv, Bucket, CloudSources, StaticCredentials, StorageBackend};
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

/// A minimal accepted `AZURE_*` environment: the account and an account
/// key. The key must be valid base64, because `build()` decodes it.
/// Supplying the environment explicitly keeps an ambient
/// AZURE_STORAGE_SAS_KEY or AZURE_USE_AZURE_CLI from deciding the
/// assertions below.
fn azure_env(extra: &[(&str, &str)]) -> AzureEnv {
    let mut pairs = vec![
        ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
        ("AZURE_STORAGE_ACCOUNT_KEY", "dGVzdC1hY2NvdW50LWtleQ=="),
    ];
    pairs.extend_from_slice(extra);
    AzureEnv::from_pairs(pairs)
}

/// [`Bucket::open_with_sources`] with an environment-independent GCS
/// builder and the accepted Azure environment.
fn open(
    spec: &str,
    endpoint: Option<&str>,
    credentials: Option<StaticCredentials>,
) -> anyhow::Result<Bucket> {
    open_with_azure(spec, endpoint, credentials, azure_env(&[]))
}

/// [`open`] with an explicit Azure environment, for the settings celld
/// refuses.
fn open_with_azure(
    spec: &str,
    endpoint: Option<&str>,
    credentials: Option<StaticCredentials>,
    azure: AzureEnv,
) -> anyhow::Result<Bucket> {
    Bucket::open_with_sources(
        spec,
        endpoint,
        "unused-region",
        credentials,
        Some("test"),
        CloudSources {
            gcs: google_env_independent_builder(),
            azure,
        },
    )
}

fn s3_credentials() -> StaticCredentials {
    StaticCredentials {
        access_key_id: "AKIA".into(),
        secret_access_key: "secret".into(),
        session_token: None,
    }
}

// Live CAS contract against a real S3-compatible, GCS, or Azure bucket,
// or against a pre-provisioned Azurite container. CELLD_CAS_LIVE keeps
// this test out of the ordinary corpus gate. A mock cannot prove that a
// provider applies a write precondition or maps its rejection correctly.
//
// Run `deno run -A tests/run.ts test` with these variables:
//
// S3-compatible:
//   CELLD_CAS_LIVE=1 CELLD_CAS_BUCKET=<bucket> CELLD_CAS_ENDPOINT=<endpoint> AWS_*=...
// GCS, with Application Default Credentials:
//   CELLD_CAS_LIVE=1 CELLD_CAS_BUCKET=gs://<bucket>
// Azure, with an account key or an identity:
//   CELLD_CAS_LIVE=1 CELLD_CAS_BUCKET=az://<container> \
//     AZURE_STORAGE_ACCOUNT_NAME=<account> AZURE_STORAGE_ACCOUNT_KEY=<key>
// Azurite, after the container exists:
//   CELLD_CAS_LIVE=1 CELLD_CAS_BUCKET=az://<container> \
//     AZURE_STORAGE_USE_EMULATOR=true
#[tokio::test]
async fn put_cas_contract_against_real_bucket() {
    if std::env::var("CELLD_CAS_LIVE").as_deref() != Ok("1") {
        eprintln!("SKIP put_cas_contract_against_real_bucket: CELLD_CAS_LIVE is not 1");
        return;
    }
    let name = std::env::var("CELLD_CAS_BUCKET").expect("CELLD_CAS_BUCKET");
    let endpoint = std::env::var("CELLD_CAS_ENDPOINT").ok();
    let region = std::env::var("AWS_REGION").unwrap_or_else(|_| "auto".into());
    // Only the S3 dialect takes static keys. Ambient AWS credentials must
    // not change a GCS or Azure run into a mixed-configuration failure.
    let s3_spec = !(name.starts_with("gs://") || name.starts_with("az://"));
    let credentials = std::env::var("AWS_ACCESS_KEY_ID")
        .ok()
        .filter(|_| s3_spec)
        .map(|access_key_id| StaticCredentials {
            access_key_id,
            secret_access_key: std::env::var("AWS_SECRET_ACCESS_KEY")
                .expect("AWS_SECRET_ACCESS_KEY"),
            session_token: std::env::var("AWS_SESSION_TOKEN").ok(),
        });
    let bucket = Bucket::open(
        &name,
        endpoint.as_deref(),
        &region,
        credentials,
        Some("cas-test"),
    )
    .expect("open bucket");

    bucket
        .probe_cas()
        .await
        .expect("the store must keep the conditional-write contract");
    eprintln!("CAS verified on {name}: create / reject-create / update / reject-stale");
}

// Live multipart contract against the same real bucket. The replica client
// switches from a single PUT to a chunked upload at 5 MiB
// (celld/crates/ltx/src/client/object_store.rs), and on Azure that means
// Put Block / Put Block List instead of Put Blob — a provider path the CAS
// matrix never reaches, because `probe_cas` writes a few bytes. The property
// under test is that the object the provider assembles from those parts is
// byte-identical to what was written, so the test reads it back and compares.
//
// `integration_s3.rs` covers this for the S3 dialect against a local fixture.
// This one takes whatever `CELLD_CAS_BUCKET` names, so one live run covers
// the multipart path on the provider being qualified. Same gate and same
// variables as the CAS matrix above.
// Live provider setup is outside the injected execution-domain boundary.
#[allow(clippy::disallowed_methods)]
#[tokio::test]
async fn multipart_round_trip_against_real_bucket() {
    use celld_ltx::ReplicaClient as _;

    if std::env::var("CELLD_CAS_LIVE").as_deref() != Ok("1") {
        eprintln!("SKIP multipart_round_trip_against_real_bucket: CELLD_CAS_LIVE is not 1");
        return;
    }
    let name = std::env::var("CELLD_CAS_BUCKET").expect("CELLD_CAS_BUCKET");
    let endpoint = std::env::var("CELLD_CAS_ENDPOINT").ok();
    let region = std::env::var("AWS_REGION").unwrap_or_else(|_| "auto".into());
    let s3_spec = !(name.starts_with("gs://") || name.starts_with("az://"));
    let credentials = std::env::var("AWS_ACCESS_KEY_ID")
        .ok()
        .filter(|_| s3_spec)
        .map(|access_key_id| StaticCredentials {
            access_key_id,
            secret_access_key: std::env::var("AWS_SECRET_ACCESS_KEY")
                .expect("AWS_SECRET_ACCESS_KEY"),
            session_token: std::env::var("AWS_SESSION_TOKEN").ok(),
        });
    let bucket = Bucket::open(
        &name,
        endpoint.as_deref(),
        &region,
        credentials,
        Some("multipart-test"),
    )
    .expect("open bucket");

    // `ObjectStoreConfig` describes only the S3 dialect, so a gs:// or az://
    // host injects a store instead. Take the same one `ltx_repl` gives the
    // replica lane, rather than the fleet bucket's: they are built from the
    // same builder today, but the replica lane is a separate construction with
    // its own transport and its own retry policy, and it is the one whose
    // uploads this test is about. The timestamp key follows the backend for the
    // reason it does in production — Azure refuses a hyphen in a metadata name.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    let config = celld_ltx::ObjectStoreConfig {
        bucket: bucket.name.clone(),
        // Unique per run, and under the fleet prefix when the spec carries one,
        // so a probe never collides with another probe or with fleet objects.
        path: format!(
            "{}multipart-probe/{nanos}-{}",
            bucket.prefix,
            std::process::id()
        ),
        timestamp_metadata_key: match bucket.backend {
            StorageBackend::Azure => celld_ltx::TimestampMetadataKey::Underscore,
            _ => celld_ltx::TimestampMetadataKey::Litestream,
        },
        ..Default::default()
    };
    let store = match bucket.backend {
        StorageBackend::Gcs => super::gcs_replica_store(&bucket.name).expect("gcs replica store"),
        StorageBackend::Azure => {
            super::azure_replica_store(&bucket.name).expect("azure replica store")
        }
        // The S3 replica store is built from the litestream-ported config in
        // `ltx_repl`, which this module cannot reach; the bucket's own store is
        // the same dialect. `integration_s3.rs` covers the S3 multipart
        // boundary directly against a local fixture.
        StorageBackend::S3 => bucket.store.clone(),
    };
    let client = celld_ltx::ObjectStoreClient::with_store(config, store);

    let data = large_ltx_file(6 * 1024 * 1024);
    assert!(
        data.len() >= 5 * 1024 * 1024,
        "the fixture must cross the multipart threshold (got {} bytes)",
        data.len()
    );

    let info = client
        .write_ltx_file(0, celld_ltx::TXID(1), celld_ltx::TXID(1), &data)
        .await
        .expect("the store must accept an LTX file uploaded in parts");
    assert_eq!(info.size, data.len() as i64);

    let got = client
        .open_ltx_file(0, celld_ltx::TXID(1), celld_ltx::TXID(1))
        .await
        .expect("the store must return the object it assembled from the parts");
    assert_eq!(got, data, "a multipart upload must read back byte-for-byte");

    client.delete_all().await.expect("cleanup");
    eprintln!(
        "multipart verified on {name}: {} bytes uploaded in parts, read back byte-exact",
        data.len()
    );
}

/// A real, decodable LTX file of at least `min_bytes`, so the upload path
/// parses a header and then chooses the chunked branch on size alone. Pages
/// are SplitMix64-filled: deterministic, and incompressible enough that a
/// transport which silently compresses cannot shrink the body below the
/// threshold. Ported from `integration_s3.rs`, which covers the same boundary
/// for the S3 dialect.
fn large_ltx_file(min_bytes: usize) -> Vec<u8> {
    use celld_ltx::ltx::{self, Header, HEADER_FLAG_NO_CHECKSUM, VERSION};
    use celld_ltx::TXID;

    let page_size: u32 = 4096;
    let lock = ltx::lock_pgno(page_size);
    let n_pages = (min_bytes / page_size as usize) + 8;

    let mut pages: Vec<(u32, Vec<u8>)> = Vec::with_capacity(n_pages);
    let mut pgno: u32 = 1;
    let mut commit: u32 = 0;
    while pages.len() < n_pages {
        if pgno == lock {
            pgno += 1;
            continue;
        }
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(pgno as u64 + 1);
        let mut buf = vec![0u8; page_size as usize];
        let mut i = 0;
        while i < buf.len() {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            let bytes = z.to_le_bytes();
            let take = bytes.len().min(buf.len() - i);
            buf[i..i + take].copy_from_slice(&bytes[..take]);
            i += take;
        }
        pages.push((pgno, buf));
        commit = pgno;
        pgno += 1;
    }

    let header = Header {
        version: VERSION,
        flags: HEADER_FLAG_NO_CHECKSUM,
        page_size,
        commit,
        min_txid: TXID(1),
        max_txid: TXID(1),
        timestamp: 0,
        pre_apply_checksum: 0,
        wal_offset: 0,
        wal_size: 0,
        wal_salt1: 0,
        wal_salt2: 0,
        node_id: 0,
    };
    ltx::encode_file(&header, &pages, 0).expect("encode a large LTX file")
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
        // az:// selects Azure Blob Storage, where NAME is the container
        // and the second segment is the key prefix, exactly as it is on
        // the other two schemes — the storage account is never in the
        // spec.
        ("az://container", StorageBackend::Azure, "container", ""),
        (
            "az://container/pre",
            StorageBackend::Azure,
            "container",
            "pre/",
        ),
        // Prefixes normalize the same way for every dialect.
        ("gs://bucket/a//b/", StorageBackend::Gcs, "bucket", "a/b/"),
        ("s3://bucket/a//b/", StorageBackend::S3, "bucket", "a/b/"),
        (
            "az://container/a//b/",
            StorageBackend::Azure,
            "container",
            "a/b/",
        ),
    ] {
        let (got_backend, got_name, got_prefix) = split_spec(spec);
        assert_eq!(got_backend, backend, "backend for {spec:?}");
        assert_eq!(got_name, name, "name for {spec:?}");
        assert_eq!(got_prefix, prefix, "prefix for {spec:?}");
    }
}

#[test]
fn open_binds_the_gs_scheme_and_prefix() {
    let bucket = open("gs://name/pre", None, None).expect("open gs bucket");
    assert_eq!(bucket.backend(), StorageBackend::Gcs);
    assert_eq!(bucket.scheme(), "gs");
    assert_eq!(bucket.name, "name");
    assert_eq!(bucket.prefix, "pre/");
}

#[test]
fn open_binds_the_az_scheme_and_prefix() {
    let bucket = open("az://container/pre", None, None).expect("open az bucket");
    assert_eq!(bucket.backend(), StorageBackend::Azure);
    assert_eq!(bucket.scheme(), "az");
    assert_eq!(bucket.name, "container");
    assert_eq!(bucket.prefix, "pre/");
}

#[test]
fn az_uses_separate_primary_lease_cas_and_replica_transports() {
    // Each open builds a new transport. The authority lease therefore
    // cannot queue behind primary traffic, CAS writes use their retry-free
    // transport, and replica uploads have an independent pool too.
    let primary = open("az://container", None, None).expect("open primary az bucket");
    let lease = open("az://container", None, None).expect("open lease az bucket");
    let replica = super::azure_replica_store_with_env(&azure_env(&[]), "container")
        .expect("open az replica store");

    assert!(!std::sync::Arc::ptr_eq(&primary.store, &primary.cas_store));
    assert!(!std::sync::Arc::ptr_eq(&primary.store, &lease.store));
    assert!(!std::sync::Arc::ptr_eq(&primary.store, &replica));
}

#[test]
fn gs_refuses_s3_endpoint_and_s3_static_credentials() {
    // The S3 dialect cannot fence on GCS (no If-Match on PUT), so mixed
    // configuration must fail at startup, not be reinterpreted.
    let error = open("gs://name", Some("https://minio.local:9000"), None)
        .err()
        .expect("gs + endpoint must refuse");
    assert!(
        error.to_string().contains("endpoint"),
        "error names the endpoint: {error:#}"
    );

    let error = open("gs://name", None, Some(s3_credentials()))
        .err()
        .expect("gs + static credentials must refuse");
    assert!(
        error.to_string().contains("credentials"),
        "error names the credentials: {error:#}"
    );
}

#[test]
fn az_refuses_s3_endpoint_and_s3_static_credentials() {
    // Azure speaks the same etag dialect as S3, but through a different
    // client with different credentials, so an S3 endpoint or an S3 key
    // pair addresses nothing here and must not be silently dropped.
    let error = open("az://container", Some("https://minio.local:9000"), None)
        .err()
        .expect("az + endpoint must refuse");
    assert!(
        error.to_string().contains("endpoint"),
        "error names the endpoint: {error:#}"
    );

    let error = open("az://container", None, Some(s3_credentials()))
        .err()
        .expect("az + static credentials must refuse");
    assert!(
        error.to_string().contains("credentials"),
        "error names the credentials: {error:#}"
    );
}

#[test]
fn az_refuses_every_setting_outside_the_accepted_set() {
    // celld accepts a storage account key, a managed identity, and a
    // workload identity, on the public Azure cloud. Everything else in
    // object_store's Azure surface refuses at startup, because a silently
    // ignored credential surfaces later as a permission error that points
    // at the container instead of the configuration, and a silently
    // honored endpoint override points a fleet at another store.
    //
    // The first four are other credential sources. The next three are the
    // escapes a denylist let through: a fabric endpoint retargets the
    // client at OneLake, the four AZURE_FABRIC_* variables form a
    // credential that wins ahead of the account key, and a skipped
    // signature makes every request anonymous. The rest are endpoint and
    // transport overrides celld sets itself.
    for variable in [
        "AZURE_STORAGE_SAS_KEY",
        "AZURE_STORAGE_TOKEN",
        "AZURE_CLIENT_SECRET",
        "AZURE_USE_AZURE_CLI",
        "AZURE_USE_FABRIC_ENDPOINT",
        "AZURE_FABRIC_SESSION_TOKEN",
        "AZURE_SKIP_SIGNATURE",
        "AZURE_STORAGE_ENDPOINT",
        "AZURE_MSI_ENDPOINT",
        "AZURE_STORAGE_AUTHORITY_HOST",
        "AZURE_DISABLE_TAGGING",
        "AZURE_CONTAINER_NAME",
        "AZURE_ALLOW_HTTP",
    ] {
        let error = open_with_azure(
            "az://container",
            None,
            None,
            azure_env(&[(variable, "true")]),
        )
        .err()
        .unwrap_or_else(|| panic!("{variable} must refuse"));
        assert!(
            error.to_string().contains(variable),
            "error names {variable}: {error:#}"
        );
    }
}

#[test]
fn az_accepts_a_managed_identity() {
    // The two credentials that need no account key. Neither can be
    // reached if the allowlist is too narrow, so pin them beside the
    // refusals above.
    let managed = AzureEnv::from_pairs([
        ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
        ("AZURE_CLIENT_ID", "00000000-0000-0000-0000-000000000000"),
    ]);
    open_with_azure("az://container", None, None, managed).expect("managed identity must open");

    // Each of the three selectors reaches the family on its own.
    for selector in [
        "AZURE_CLIENT_ID",
        "AZURE_OBJECT_ID",
        "AZURE_MSI_RESOURCE_ID",
    ] {
        let env = AzureEnv::from_pairs([
            ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
            (selector, "00000000-0000-0000-0000-000000000000"),
        ]);
        open_with_azure("az://container", None, None, env)
            .unwrap_or_else(|error| panic!("{selector} must open: {error:#}"));
    }
}

#[test]
fn az_refuses_two_managed_identity_selectors() {
    // These three are not aliases, so the duplicate-alias check does not
    // see them, and object_store resolves a pair by precedence instead:
    // client_id, then object_id, then msi_res_id. The node would then
    // authenticate as an identity the operator did not select, and the
    // mistake would surface as a permission error against the container.
    for (first, second) in [
        ("AZURE_CLIENT_ID", "AZURE_OBJECT_ID"),
        ("AZURE_CLIENT_ID", "AZURE_MSI_RESOURCE_ID"),
        ("AZURE_OBJECT_ID", "AZURE_MSI_RESOURCE_ID"),
    ] {
        let env = AzureEnv::from_pairs([
            ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
            (first, "00000000-0000-0000-0000-000000000000"),
            (second, "22222222-2222-2222-2222-222222222222"),
        ]);
        let error = open_with_azure("az://container", None, None, env)
            .err()
            .unwrap_or_else(|| panic!("{first} with {second} must refuse"));
        let message = error.to_string();
        assert!(message.contains(first), "error names {first}: {error:#}");
        assert!(message.contains(second), "error names {second}: {error:#}");
    }
}

#[test]
fn az_accepts_the_standard_aks_workload_identity_environment() {
    // The AKS workload-identity webhook injects all four identity
    // variables. Its public authority host commonly carries a trailing
    // slash, so celld must accept and normalize that canonical spelling.
    let workload = AzureEnv::from_pairs([
        ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
        ("AZURE_AUTHORITY_HOST", "https://login.microsoftonline.com/"),
        ("AZURE_CLIENT_ID", "00000000-0000-0000-0000-000000000000"),
        ("AZURE_TENANT_ID", "11111111-1111-1111-1111-111111111111"),
        ("AZURE_FEDERATED_TOKEN_FILE", "/var/run/secrets/token"),
    ]);
    open_with_azure("az://container", None, None, workload).expect("workload identity must open");
}

#[test]
fn az_refuses_a_non_public_authority_host() {
    for authority in [
        "https://login.microsoftonline.us/",
        "https://identity.example.test/",
    ] {
        let env = AzureEnv::from_pairs([
            ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
            ("AZURE_AUTHORITY_HOST", authority),
            ("AZURE_CLIENT_ID", "00000000-0000-0000-0000-000000000000"),
            ("AZURE_TENANT_ID", "11111111-1111-1111-1111-111111111111"),
            ("AZURE_FEDERATED_TOKEN_FILE", "/var/run/secrets/token"),
        ]);
        let error = open_with_azure("az://container", None, None, env)
            .err()
            .unwrap_or_else(|| panic!("authority host {authority:?} must refuse"));
        assert!(
            error.to_string().contains("AZURE_AUTHORITY_HOST"),
            "error names the authority host: {error:#}"
        );
        assert!(
            error.to_string().contains("public Azure"),
            "error names the public-cloud policy: {error:#}"
        );
    }
}

#[test]
fn az_refuses_mixed_credential_families() {
    for (label, extra) in [
        (
            "account key plus managed identity",
            vec![("AZURE_OBJECT_ID", "22222222-2222-2222-2222-222222222222")],
        ),
        (
            "account key plus workload identity",
            vec![
                ("AZURE_CLIENT_ID", "00000000-0000-0000-0000-000000000000"),
                ("AZURE_TENANT_ID", "11111111-1111-1111-1111-111111111111"),
                ("AZURE_FEDERATED_TOKEN_FILE", "/var/run/secrets/token"),
            ],
        ),
    ] {
        let error = open_with_azure(
            "az://container",
            None,
            None,
            azure_env(extra.as_slice()),
        )
        .err()
        .unwrap_or_else(|| panic!("{label} must refuse"));
        assert!(
            error.to_string().contains("credential families"),
            "{label} names the mixed-family error: {error:#}"
        );
    }

    let workload_and_managed = AzureEnv::from_pairs([
        ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
        ("AZURE_CLIENT_ID", "00000000-0000-0000-0000-000000000000"),
        ("AZURE_TENANT_ID", "11111111-1111-1111-1111-111111111111"),
        ("AZURE_FEDERATED_TOKEN_FILE", "/var/run/secrets/token"),
        ("AZURE_OBJECT_ID", "22222222-2222-2222-2222-222222222222"),
    ]);
    let error = open_with_azure("az://container", None, None, workload_and_managed)
        .err()
        .expect("workload identity plus managed identity must refuse");
    assert!(
        error.to_string().contains("credential families"),
        "mixed-family error is explicit: {error:#}"
    );
}

#[test]
fn az_refuses_duplicate_aliases_for_one_config_key() {
    for (first, second) in [
        ("AZURE_STORAGE_ACCOUNT_KEY", "AZURE_STORAGE_ACCESS_KEY"),
        ("AZURE_CLIENT_ID", "AZURE_STORAGE_CLIENT_ID"),
    ] {
        let env = AzureEnv::from_pairs([
            ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
            (first, "dGVzdC1hY2NvdW50LWtleQ=="),
            (second, "dGVzdC1hY2NvdW50LWtleQ=="),
        ]);
        let error = open_with_azure("az://container", None, None, env)
            .err()
            .unwrap_or_else(|| panic!("aliases {first} and {second} must refuse"));
        let message = error.to_string();
        assert!(message.contains(first), "error names {first}: {error:#}");
        assert!(message.contains(second), "error names {second}: {error:#}");
    }
}

#[test]
fn az_refuses_an_incomplete_workload_identity() {
    for extra in [
        vec![("AZURE_TENANT_ID", "11111111-1111-1111-1111-111111111111")],
        vec![("AZURE_FEDERATED_TOKEN_FILE", "/var/run/secrets/token")],
        vec![
            ("AZURE_CLIENT_ID", "00000000-0000-0000-0000-000000000000"),
            ("AZURE_TENANT_ID", "11111111-1111-1111-1111-111111111111"),
        ],
    ] {
        let mut pairs = vec![("AZURE_STORAGE_ACCOUNT_NAME", "celldtest")];
        pairs.extend(extra);
        let error = open_with_azure(
            "az://container",
            None,
            None,
            AzureEnv::from_pairs(pairs),
        )
        .err()
        .expect("an incomplete workload identity must refuse");
        assert!(
            error.to_string().contains("workload identity requires"),
            "error names the complete workload family: {error:#}"
        );
    }
}

#[test]
fn az_ignores_an_unrecognized_azure_variable() {
    open_with_azure(
        "az://container",
        None,
        None,
        azure_env(&[("AZURE_SOMETHING_OBJECT_STORE_DOES_NOT_PARSE", "value")]),
    )
    .expect("an unrecognized Azure variable must remain outside object_store configuration");
}

#[test]
fn az_needs_a_storage_account() {
    // The container is the spec's NAME, so the account has nowhere else
    // to come from and its absence must be said plainly.
    let env = AzureEnv::from_pairs([("AZURE_STORAGE_ACCOUNT_KEY", "dGVzdC1hY2NvdW50LWtleQ==")]);
    let error = open_with_azure("az://container", None, None, env)
        .err()
        .expect("az without an account must refuse");
    assert!(
        error.to_string().contains("AZURE_STORAGE_ACCOUNT_NAME"),
        "error names the account variable: {error:#}"
    );
}

#[test]
fn the_emulator_switch_admits_no_second_reading() {
    // Azurite is the one endpoint override celld allows. celld parses the
    // switch itself and hands object_store a parsed bool, because
    // object_store's own parse accepts y and n as well as true and false.
    // A value only one of the two parsers accepts must fail loudly: if
    // celld read it as "off" while the client read it as "on", celld
    // would validate a production configuration while the client talked
    // to a local Azurite, and two such nodes would each own every cell.
    let env = AzureEnv::from_pairs([("AZURE_STORAGE_USE_EMULATOR", "true")]);
    open_with_azure("az://container", None, None, env).expect("azurite must open");

    for value in ["y", "on", "yes", "1extra", ""] {
        let env = AzureEnv::from_pairs([
            ("AZURE_STORAGE_ACCOUNT_NAME", "celldtest"),
            ("AZURE_STORAGE_USE_EMULATOR", value),
        ]);
        // An empty value is dropped, so it leaves a plain account
        // configuration; every other unrecognized value must refuse.
        let opened = open_with_azure("az://container", None, None, env);
        if value.is_empty() {
            opened.expect("an empty emulator switch is no switch");
            continue;
        }
        let error = opened
            .err()
            .unwrap_or_else(|| panic!("emulator switch {value:?} must refuse"));
        assert!(
            error.to_string().contains("AZURE_STORAGE_USE_EMULATOR"),
            "error names the emulator switch: {error:#}"
        );
    }

    // false is unambiguous, and it leaves the production requirements in
    // place rather than skipping them.
    let env = AzureEnv::from_pairs([("AZURE_STORAGE_USE_EMULATOR", "false")]);
    let error = open_with_azure("az://container", None, None, env)
        .err()
        .expect("a disabled emulator still needs an account");
    assert!(
        error.to_string().contains("AZURE_STORAGE_ACCOUNT_NAME"),
        "error names the account variable: {error:#}"
    );
}

#[test]
fn the_token_dialect_extracts_the_right_field_and_refuses_absence() {
    let etag = || Some("\"etag-1\"".to_string());
    let generation = || Some("1754868000000000".to_string());

    // S3 tokens are etags; the generation is ignored.
    let token = StorageBackend::S3.token(etag(), generation()).unwrap();
    assert_eq!(token, "\"etag-1\"");
    // Azure tokens are etags too. Put Blob applies If-None-Match and
    // If-Match, so Azure needs no dialect of its own.
    let token = StorageBackend::Azure.token(etag(), generation()).unwrap();
    assert_eq!(token, "\"etag-1\"");
    // GCS tokens are generations; the etag is ignored, because GCS
    // ignores etags on writes and a stored etag could never fence.
    let token = StorageBackend::Gcs.token(etag(), generation()).unwrap();
    assert_eq!(token, "1754868000000000");

    // A missing or empty backend-specific token is an error even when
    // the other dialect's field is present — never an empty token a
    // later conditional write would send as a real precondition.
    assert!(StorageBackend::S3.token(None, generation()).is_err());
    assert!(StorageBackend::S3
        .token(Some(String::new()), generation())
        .is_err());
    assert!(StorageBackend::Azure.token(None, generation()).is_err());
    assert!(StorageBackend::Azure
        .token(Some(String::new()), generation())
        .is_err());
    assert!(StorageBackend::Gcs.token(etag(), None).is_err());
    assert!(StorageBackend::Gcs
        .token(etag(), Some(String::new()))
        .is_err());
}

#[test]
fn the_update_precondition_carries_the_token_in_the_dialect_field() {
    for backend in [StorageBackend::S3, StorageBackend::Azure] {
        let update = backend.update("\"etag-1\"");
        assert_eq!(update.e_tag.as_deref(), Some("\"etag-1\""));
        assert_eq!(update.version, None, "{backend:?} must not send a version");
    }

    let update = StorageBackend::Gcs.update("1754868000000000");
    assert_eq!(update.version.as_deref(), Some("1754868000000000"));
    assert_eq!(
        update.e_tag, None,
        "GCS must not send an etag — object_store would refuse the update without a version"
    );
}

#[test]
fn cas_rejection_classification_accepts_both_provider_conflict_errors_only() {
    let source = || Box::new(std::io::Error::other("provider response"));
    for error in [
        object_store::Error::AlreadyExists {
            path: "key".into(),
            source: source(),
        },
        object_store::Error::Precondition {
            path: "key".into(),
            source: source(),
        },
    ] {
        assert!(
            super::is_clean_cas_rejection(&error),
            "a first-writer-wins conflict must be a clean rejection: {error}"
        );
    }

    let ambiguous = object_store::Error::Generic {
        store: "test",
        source: source(),
    };
    assert!(
        !super::is_clean_cas_rejection(&ambiguous),
        "an ambiguous provider error must remain Err"
    );
}

#[test]
fn the_replica_store_builds_for_a_gs_bucket() {
    super::gcs_replica_store_with_builder(google_env_independent_builder(), "name")
        .expect("build gs replica store");
}

#[test]
fn the_replica_store_builds_for_an_az_container() {
    // The replica lane narrows configuration the same way the fleet
    // client does, so one seam decides both.
    super::azure_replica_store_with_env(&azure_env(&[]), "container")
        .expect("build az replica store");
    let error = super::azure_replica_store_with_env(
        &azure_env(&[("AZURE_USE_FABRIC_ENDPOINT", "true")]),
        "container",
    )
    .expect_err("the replica lane must refuse a fabric endpoint too");
    assert!(
        error.to_string().contains("AZURE_USE_FABRIC_ENDPOINT"),
        "error names the fabric endpoint: {error:#}"
    );
}

// Env mutation is process-global, so the cases run in one test body
// rather than racing each other across the harness's threads. No other
// test in this binary mutates these variables.
#[test]
fn env_endpoint_resolves_the_aws_sdk_variables() {
    let vars = ["AWS_ENDPOINT_URL", "AWS_ENDPOINT"];
    let saved: Vec<_> = vars.iter().map(|v| (*v, std::env::var(v).ok())).collect();
    for v in vars {
        std::env::remove_var(v);
    }

    assert_eq!(super::resolve_env_endpoint(), None);

    std::env::set_var("AWS_ENDPOINT", "http://older:9000");
    assert_eq!(
        super::resolve_env_endpoint().as_deref(),
        Some("http://older:9000")
    );

    std::env::set_var("AWS_ENDPOINT_URL", "http://standard:9000");
    assert_eq!(
        super::resolve_env_endpoint().as_deref(),
        Some("http://standard:9000"),
        "AWS_ENDPOINT_URL outranks AWS_ENDPOINT"
    );

    std::env::set_var("AWS_ENDPOINT_URL", "");
    assert_eq!(
        super::resolve_env_endpoint().as_deref(),
        Some("http://older:9000"),
        "an empty variable is not an endpoint"
    );

    for (v, value) in saved {
        match value {
            Some(value) => std::env::set_var(v, value),
            None => std::env::remove_var(v),
        }
    }
}
