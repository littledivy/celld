use rusqlite::{backup::Backup, Connection, OpenFlags};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileVersion {
    len: u64,
    modified_ns: u128,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DatabaseVersion {
    database: FileVersion,
    wal: Option<FileVersion>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fake litestream: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [command, flag, config] if command == "replicate" && flag == "-config" => {
            replicate(Path::new(config))
        }
        [command, flag, output, source] if command == "restore" && flag == "-o" => {
            restore(Path::new(output), source)
        }
        _ => Err("expected `replicate -config FILE` or `restore -o FILE URL`".into()),
    }
}

fn replicate(config_path: &Path) -> Result<(), String> {
    let curl = Command::new("curl")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("curl is required by the fake replicator: {error}"))?;
    if !curl.success() {
        return Err(format!(
            "curl is required by the fake replicator but exited with {curl}"
        ));
    }
    let config = fs::read_to_string(config_path).map_err(|error| error.to_string())?;
    if let Some(path) = std::env::var_os("CELLD_FAKE_LITESTREAM_ENV_FILE") {
        let value = [
            "AWS_ACCESS_KEY_ID",
            "AWS_SECRET_ACCESS_KEY",
            "AWS_SESSION_TOKEN",
            "AWS_REGION",
        ]
        .into_iter()
        .map(|name| format!("{name}={}\n", std::env::var(name).unwrap_or_default()))
        .collect::<String>();
        fs::write(path, value).map_err(|error| error.to_string())?;
    }
    if let Some(path) = std::env::var_os("CELLD_FAKE_LITESTREAM_CONFIG_FILE") {
        fs::write(path, &config).map_err(|error| error.to_string())?;
    }
    let watch = config_value(&config, "dir")
        .map(PathBuf::from)
        .ok_or_else(|| "replication config has no directory".to_string())?;
    let replica = config_value(&config, "url")
        .ok_or_else(|| "replication config has no replica URL".to_string())?;
    let destination = http_url(&replica)?;
    let parent = unsafe { libc::getppid() };
    if let Some(path) = std::env::var_os("CELLD_FAKE_LITESTREAM_PID_FILE") {
        fs::write(path, format!("{} {parent}\n", std::process::id()))
            .map_err(|error| error.to_string())?;
    }
    if let Ok(marker) = std::env::var("CELLD_FAKE_LITESTREAM_LOG_MARKER") {
        eprintln!("{marker}");
    }
    // Serve the litestream control socket. Without it celld's `sync_wait`
    // reports `Unsupported` and silently falls back to an ungated
    // consume-delete, so every test would exercise the fallback and never the
    // replication gate that production actually runs.
    if let Some(path) = config_value(&config, "path") {
        serve_control_socket(PathBuf::from(path));
    }
    let ignore_parent = std::env::var_os("CELLD_FAKE_LITESTREAM_IGNORE_PARENT").is_some();
    let pause_file = std::env::var_os("CELLD_FAKE_LITESTREAM_PAUSE_FILE").map(PathBuf::from);
    let exit_file = std::env::var_os("CELLD_FAKE_LITESTREAM_EXIT_FILE").map(PathBuf::from);
    let mut sequence = 0_u64;
    let mut replicated = HashMap::<PathBuf, DatabaseVersion>::new();

    while ignore_parent || unsafe { libc::getppid() } == parent {
        if exit_file.as_ref().is_some_and(|path| path.exists()) {
            return Err("injected replication process exit".to_string());
        }
        if pause_file.as_ref().is_some_and(|path| path.exists()) {
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        let mut databases = Vec::new();
        match collect_sqlite(&watch, &mut databases) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                thread::sleep(Duration::from_millis(25));
                continue;
            }
            Err(error) => return Err(error.to_string()),
        }
        let present = databases.iter().cloned().collect::<HashSet<_>>();
        replicated.retain(|database, _| present.contains(database));
        for database in databases {
            let Some(version) = database_version(&database) else {
                continue;
            };
            if replicated.get(&database) == Some(&version) {
                continue;
            }
            sequence += 1;
            let snapshot = std::env::temp_dir().join(format!(
                "cells-fake-litestream-{}-{sequence}.snapshot",
                std::process::id()
            ));
            if sqlite_snapshot(&database, &snapshot).is_ok() {
                if let Ok(relative) = database.strip_prefix(&watch) {
                    let relative = relative.to_string_lossy().replace('\\', "/");
                    let target = format!(
                        "{}/{relative}/snapshot.sqlite",
                        destination.trim_end_matches('/')
                    );
                    if curl_upload(&snapshot, &target).is_ok() {
                        replicated.insert(database.clone(), version);
                    }
                }
            }
            let _ = fs::remove_file(snapshot);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn database_version(database: &Path) -> Option<DatabaseVersion> {
    Some(DatabaseVersion {
        database: file_version(database)?,
        wal: file_version(Path::new(&format!("{}-wal", database.display()))),
    })
}

fn file_version(path: &Path) -> Option<FileVersion> {
    let metadata = path.metadata().ok()?;
    let modified_ns = metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(FileVersion {
        len: metadata.len(),
        modified_ns,
    })
}

/// Answer `POST /sync` the way litestream's control socket does. The reply is
/// controlled by `CELLD_FAKE_LITESTREAM_SYNC`: `ok` (default) reports the
/// commit durable, `reject` answers 500 so celld sees `SyncWait::Failed`, and
/// `hang` never answers so celld's own timeout fires.
fn serve_control_socket(path: PathBuf) {
    let _ = fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            // Silence here would send every test down the `Unsupported`
            // fallback while looking like a passing replication gate.
            eprintln!(
                "fake litestream: control socket bind failed at {} ({} bytes): {error}",
                path.display(),
                path.as_os_str().len(),
            );
            return;
        }
    };
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer_sync(stream));
        }
    });
}

fn registered_paths() -> &'static std::sync::Mutex<HashSet<String>> {
    static REGISTERED: std::sync::OnceLock<std::sync::Mutex<HashSet<String>>> =
        std::sync::OnceLock::new();
    REGISTERED.get_or_init(Default::default)
}

/// Pull the string value of `"key"` out of a flat JSON body without a JSON
/// dependency. Paths never contain quotes here.
fn json_string_value(body: &str, key: &str) -> Option<String> {
    let start = body.find(&format!("\"{key}\":\""))? + key.len() + 4;
    Some(body[start..start + body[start..].find('"')?].to_string())
}

/// The sync mode, re-read per request so a test can arm an alarm against a
/// working replica and only then degrade it. A write cannot be acknowledged
/// while sync is broken, so a fixture that starts broken can never reach the
/// state whose behaviour it wants to observe.
fn sync_mode() -> String {
    if let Some(path) = std::env::var_os("CELLD_FAKE_LITESTREAM_SYNC_MODE_FILE") {
        if let Ok(mode) = fs::read_to_string(path) {
            return mode.trim().to_string();
        }
    }
    std::env::var("CELLD_FAKE_LITESTREAM_SYNC").unwrap_or_default()
}

fn answer_sync(mut stream: UnixStream) {
    let mode = sync_mode();
    if mode == "hang" {
        thread::sleep(Duration::from_secs(3600));
        return;
    }
    // Read the whole request so the peer's write completes before we reply.
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let mut line = String::new();
    let mut content_length = 0_usize;
    while reader.read_line(&mut line).is_ok_and(|read| read > 0) {
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = value.trim().parse().unwrap_or(0);
        }
        line.clear();
    }
    let mut body = vec![0_u8; content_length];
    let _ = std::io::Read::read_exact(&mut reader, &mut body);
    let body = String::from_utf8_lossy(&body).into_owned();
    let path = json_string_value(&body, "path").unwrap_or_default();

    // Log every /sync (not /register) so a test can count durability proofs —
    // the co-hosted output gate must prove each write, not just the first.
    if request_line.starts_with("POST /sync") {
        if let Ok(log) = std::env::var("CELLD_FAKE_LITESTREAM_SYNC_LOG") {
            if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = writeln!(file, "{path}");
            }
        }
    }
    let response = if request_line.starts_with("POST /register") {
        // Idempotent, like litestream's control server. Record for tests.
        registered_paths().lock().unwrap().insert(path.clone());
        if let Ok(log) = std::env::var("CELLD_FAKE_LITESTREAM_REGISTER_LOG") {
            if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(log) {
                let _ = writeln!(file, "{path}");
            }
        }
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
    } else if mode == "reject" {
        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n"
    } else if mode == "unregistered" && !registered_paths().lock().unwrap().contains(&path) {
        // The directory watcher never saw this db: real litestream's /sync
        // answers 404 and the db is not replicating at all.
        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"
    } else {
        // Deliberately dishonest: 200 without uploading, where real
        // litestream uploads first. Making the acknowledged sync upload is
        // filed as its own change — it shifts alarm-coverage timing across
        // the suite (transientCapacityWaitsForPressureShedding's pinned
        // residents become evictable before its pending-window assertion).
        "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"
    };
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn restore(output: &Path, source: &str) -> Result<(), String> {
    if std::env::var_os("CELLD_FAKE_LITESTREAM_RESTORE_MODE_FILE")
        .and_then(|path| fs::read_to_string(path).ok())
        .is_some_and(|mode| mode.trim() == "hang")
    {
        thread::sleep(Duration::from_secs(3600));
    }
    let source = format!(
        "{}/snapshot.sqlite",
        http_url(source)?.trim_end_matches('/')
    );
    let status = Command::new("curl")
        .args(["-fsS", "-o"])
        .arg(output)
        .arg(source)
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("restore request exited with {status}"))
    }
}

fn config_value(config: &str, key: &str) -> Option<String> {
    config.lines().find_map(|line| {
        let line = line.trim().trim_start_matches("- ");
        let (candidate, value) = line.split_once(':')?;
        (candidate.trim() == key).then(|| value.trim().trim_matches('"').to_string())
    })
}

fn http_url(storage_url: &str) -> Result<String, String> {
    let (base, query) = storage_url
        .split_once('?')
        .ok_or_else(|| "test storage URL has no endpoint".to_string())?;
    let endpoint = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("endpoint="))
        .ok_or_else(|| "test storage URL has no endpoint".to_string())?;
    let path = base
        .strip_prefix("s3://")
        .ok_or_else(|| "test storage URL is not s3://".to_string())?;
    Ok(format!("http://{endpoint}/{path}"))
}

fn collect_sqlite(directory: &Path, output: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_sqlite(&path, output)?;
        } else if path.extension().and_then(|value| value.to_str()) == Some("sqlite") {
            output.push(path);
        }
    }
    Ok(())
}

fn sqlite_snapshot(source: &Path, destination: &Path) -> Result<(), rusqlite::Error> {
    let source = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut destination = Connection::open(destination)?;
    let backup = Backup::new(&source, &mut destination)?;
    backup.run_to_completion(64, Duration::from_millis(5), None)?;
    Ok(())
}

fn curl_upload(source: &Path, destination: &str) -> Result<(), String> {
    // A SIGKILL test may remove its inherited TMPDIR while this orphaned
    // replica is finishing one iteration. Open the snapshot before spawning
    // curl and stream the held file descriptor; an unlink after this point is
    // harmless and cannot make curl print an @file error during teardown.
    let source = fs::File::open(source).map_err(|error| error.to_string())?;
    let status = Command::new("curl")
        .args(["-fsS", "-X", "PUT", "--data-binary", "@-"])
        .arg(destination)
        .stdin(Stdio::from(source))
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("upload request exited with {status}"))
    }
}
