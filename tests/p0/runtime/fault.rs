// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// Test-only SQLite VFS wrappers. They delegate real I/O to the process
// default VFS and expose deterministic callbacks, operation faults, and a
// visible-versus-durable persistence log. Production binaries contain none
// of this code and no seam for it.
use rand::RngCore as _;
use rusqlite::ffi;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_char;
use std::ffi::c_int;
use std::ffi::c_void;
use std::ffi::CStr;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock, Weak};
use std::time::Duration;

const FAULT_VFS_NAME: &std::ffi::CStr = c"cells-fault-vfs";
const HOST_VFS_NAME: &std::ffi::CStr = c"cells-host-vfs";

thread_local! {
    static WRITE_FAULT: Cell<bool> = const { Cell::new(false) };
    static CONNECTION_ROLE: RefCell<Option<&'static str>> = const { RefCell::new(None) };
    static CALLBACK_SCOPE: RefCell<Option<Weak<PersistenceInner>>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PersistenceFault {
    WriteIoErr,
    ShortWrite { accepted: usize },
    SyncIoErr,
    TruncateIoErr,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum PersistenceEvent {
    Initial {
        sequence: u64,
        path: String,
        bytes: Vec<u8>,
    },
    Open {
        sequence: u64,
        path: String,
        role: String,
        flags: c_int,
    },
    Write {
        sequence: u64,
        path: String,
        offset: u64,
        requested: Vec<u8>,
        accepted: Vec<u8>,
        result: c_int,
    },
    Truncate {
        sequence: u64,
        path: String,
        size: u64,
        result: c_int,
    },
    Sync {
        sequence: u64,
        path: String,
        flags: c_int,
        result: c_int,
    },
    Persist {
        sequence: u64,
        path: String,
        write_sequence: u64,
        start: usize,
        len: usize,
    },
    Delete {
        sequence: u64,
        path: String,
        sync_dir: bool,
        result: c_int,
    },
    Callback {
        sequence: u64,
        name: String,
        value: Vec<u8>,
        domain_owned: bool,
    },
}

impl PersistenceEvent {
    pub(crate) fn sequence(&self) -> u64 {
        match self {
            Self::Initial { sequence, .. }
            | Self::Open { sequence, .. }
            | Self::Write { sequence, .. }
            | Self::Truncate { sequence, .. }
            | Self::Sync { sequence, .. }
            | Self::Persist { sequence, .. }
            | Self::Delete { sequence, .. }
            | Self::Callback { sequence, .. } => *sequence,
        }
    }
}

#[derive(Clone)]
enum PendingMutation {
    Write {
        sequence: u64,
        offset: usize,
        bytes: Vec<u8>,
    },
    Truncate {
        size: usize,
    },
}

struct PersistenceFile {
    visible: Option<Vec<u8>>,
    durable: Option<Vec<u8>>,
    pending: Vec<PendingMutation>,
}

struct ArmedFault {
    suffix: String,
    fault: PersistenceFault,
}

#[derive(Default)]
struct PersistenceState {
    next_sequence: u64,
    files: BTreeMap<String, PersistenceFile>,
    events: Vec<PersistenceEvent>,
    faults: VecDeque<ArmedFault>,
}

struct PersistenceInner {
    root: PathBuf,
    state: Mutex<PersistenceState>,
    ambient_callbacks: AtomicBool,
    prng_seeded: AtomicBool,
}

impl Drop for PersistenceInner {
    fn drop(&mut self) {
        if self.prng_seeded.load(Ordering::SeqCst) {
            // Restore ordinary SQLite seeding before another seeded scope
            // starts. Unseeded parent-process tests must not touch SQLite's
            // process-global PRNG.
            unsafe {
                ffi::sqlite3_test_control(
                    ffi::SQLITE_TESTCTRL_PRNG_SEED,
                    0 as c_int,
                    std::ptr::null_mut::<ffi::sqlite3>(),
                );
            }
        }
        let (active, wake) = persistence_gate();
        *active.lock().unwrap() = false;
        wake.notify_one();
    }
}

#[derive(Clone)]
pub(crate) struct PersistenceScope {
    inner: Arc<PersistenceInner>,
}

fn persistence_scopes() -> &'static Mutex<Vec<Weak<PersistenceInner>>> {
    static SCOPES: OnceLock<Mutex<Vec<Weak<PersistenceInner>>>> = OnceLock::new();
    SCOPES.get_or_init(|| Mutex::new(Vec::new()))
}

fn persistence_gate() -> &'static (Mutex<bool>, Condvar) {
    static GATE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
    GATE.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

fn apply_write(image: &mut Option<Vec<u8>>, offset: usize, bytes: &[u8]) {
    let image = image.get_or_insert_with(Vec::new);
    let end = offset.saturating_add(bytes.len());
    if image.len() < end {
        image.resize(end, 0);
    }
    image[offset..end].copy_from_slice(bytes);
}

fn apply_truncate(image: &mut Option<Vec<u8>>, size: usize) {
    let image = image.get_or_insert_with(Vec::new);
    image.resize(size, 0);
}

fn relative_path(inner: &PersistenceInner, path: &Path) -> Option<String> {
    path.strip_prefix(&inner.root)
        .ok()
        .map(|relative| relative.to_string_lossy().replace('\\', "/"))
}

fn scope_for_path(path: &Path) -> Option<(Arc<PersistenceInner>, String)> {
    let mut scopes = persistence_scopes().lock().unwrap();
    let mut live = Vec::with_capacity(scopes.len());
    let mut found = None;
    for weak in scopes.drain(..) {
        let Some(inner) = weak.upgrade() else {
            continue;
        };
        if let Some(relative) = relative_path(&inner, path) {
            let replace =
                found
                    .as_ref()
                    .is_none_or(|(current, _): &(Arc<PersistenceInner>, String)| {
                        inner.root.as_os_str().len() > current.root.as_os_str().len()
                    });
            if replace {
                found = Some((inner.clone(), relative));
            }
        }
        live.push(Arc::downgrade(&inner));
    }
    *scopes = live;
    found
}

impl PersistenceScope {
    pub(crate) fn new(root: &Path) -> std::io::Result<Self> {
        install();
        let root = std::fs::canonicalize(root)?;
        let (active, wake) = persistence_gate();
        let mut locked = active.lock().unwrap();
        while *locked {
            locked = wake.wait(locked).unwrap();
        }
        *locked = true;
        drop(locked);
        let inner = Arc::new(PersistenceInner {
            root,
            state: Mutex::new(PersistenceState::default()),
            ambient_callbacks: AtomicBool::new(false),
            prng_seeded: AtomicBool::new(false),
        });
        persistence_scopes()
            .lock()
            .unwrap()
            .push(Arc::downgrade(&inner));
        Ok(Self { inner })
    }

    /// Count owners that can delay this scope's process-global gate release.
    pub(crate) fn retained_owners(&self) -> usize {
        // Exclude transient upgrades for unrelated paths while counting.
        let scopes = persistence_scopes().lock().unwrap();
        let retained = Arc::strong_count(&self.inner).saturating_sub(1);
        drop(scopes);
        retained
    }

    /// Reset SQLite's process PRNG to a tape-derived seed. SQLite caches a
    /// process-global PRNG above xRandomness, so the VFS callback alone cannot
    /// make rollback-journal nonces and WAL salts byte-identical on replay.
    pub(crate) fn seed_sqlite_prng(&self, seed: u64) {
        let seed = (seed ^ (seed >> 32)) as c_int;
        let seed = if seed == 0 { 1 } else { seed };
        self.inner.prng_seeded.store(true, Ordering::SeqCst);
        unsafe {
            ffi::sqlite3_test_control(
                ffi::SQLITE_TESTCTRL_PRNG_SEED,
                seed,
                std::ptr::null_mut::<ffi::sqlite3>(),
            );
        }
        record_callback_for_scope(
            &self.inner,
            "sqlite_prng_seed",
            seed.to_le_bytes().to_vec(),
            true,
        );
    }

    pub(crate) fn events(&self) -> Vec<PersistenceEvent> {
        self.inner.state.lock().unwrap().events.clone()
    }

    pub(crate) fn visible_images(&self) -> BTreeMap<String, Vec<u8>> {
        self.inner
            .state
            .lock()
            .unwrap()
            .files
            .iter()
            .filter_map(|(path, file)| file.visible.clone().map(|bytes| (path.clone(), bytes)))
            .collect()
    }

    pub(crate) fn durable_images(&self) -> BTreeMap<String, Vec<u8>> {
        self.inner
            .state
            .lock()
            .unwrap()
            .files
            .iter()
            .filter_map(|(path, file)| file.durable.clone().map(|bytes| (path.clone(), bytes)))
            .collect()
    }

    pub(crate) fn arm_fault(&self, suffix: impl Into<String>, fault: PersistenceFault) {
        self.inner
            .state
            .lock()
            .unwrap()
            .faults
            .push_back(ArmedFault {
                suffix: suffix.into(),
                fault,
            });
    }

    pub(crate) fn pending_faults(&self) -> usize {
        self.inner.state.lock().unwrap().faults.len()
    }

    pub(crate) fn persist_last_write_prefix(
        &self,
        suffix: &str,
        len: usize,
    ) -> Result<u64, String> {
        let mut state = self.inner.state.lock().unwrap();
        let found = state
            .files
            .iter()
            .filter(|(path, _)| path.ends_with(suffix))
            .flat_map(|(path, file)| {
                file.pending
                    .iter()
                    .filter_map(move |mutation| match mutation {
                        PendingMutation::Write {
                            sequence,
                            offset,
                            bytes,
                        } => Some((path.clone(), *sequence, *offset, bytes.clone())),
                        PendingMutation::Truncate { .. } => None,
                    })
            })
            .max_by_key(|(_, sequence, _, _)| *sequence)
            .ok_or_else(|| format!("no pending write ending in {suffix:?}"))?;
        let (path, write_sequence, offset, bytes) = found;
        let persisted = len.min(bytes.len());
        let sequence = state.next_sequence;
        state.next_sequence = state.next_sequence.saturating_add(1);
        let file = state.files.get_mut(&path).unwrap();
        apply_write(&mut file.durable, offset, &bytes[..persisted]);
        state.events.push(PersistenceEvent::Persist {
            sequence,
            path,
            write_sequence,
            start: 0,
            len: persisted,
        });
        Ok(write_sequence)
    }

    pub(crate) fn set_ambient_callback_sabotage(&self, enabled: bool) {
        self.inner
            .ambient_callbacks
            .store(enabled, Ordering::SeqCst);
    }
}

pub fn set_write_fault(enabled: bool) {
    WRITE_FAULT.with(|flag| flag.set(enabled));
}

fn write_fault_armed() -> bool {
    WRITE_FAULT.try_with(Cell::get).unwrap_or(false)
}

fn current_connection_role() -> String {
    CONNECTION_ROLE
        .try_with(|role| role.borrow().unwrap_or("unlabeled").to_string())
        .unwrap_or_else(|_| "unlabeled".to_string())
}

struct ConnectionRoleGuard<'a> {
    current: &'a RefCell<Option<&'static str>>,
    previous: Option<&'static str>,
}

impl Drop for ConnectionRoleGuard<'_> {
    fn drop(&mut self) {
        self.current.replace(self.previous);
    }
}

pub(crate) fn with_connection_role<T>(role: &'static str, operation: impl FnOnce() -> T) -> T {
    CONNECTION_ROLE.with(|current| {
        let _guard = ConnectionRoleGuard {
            current,
            previous: current.replace(Some(role)),
        };
        operation()
    })
}

fn next_sequence(state: &mut PersistenceState) -> u64 {
    let sequence = state.next_sequence;
    state.next_sequence = state.next_sequence.saturating_add(1);
    sequence
}

fn bind_persistence_file(
    scope: Arc<PersistenceInner>,
    path: String,
    absolute: &Path,
    flags: c_int,
) -> FileBinding {
    let bytes = std::fs::read(absolute).unwrap_or_default();
    let mut state = scope.state.lock().unwrap();
    if !state.files.contains_key(&path) {
        let sequence = next_sequence(&mut state);
        state.events.push(PersistenceEvent::Initial {
            sequence,
            path: path.clone(),
            bytes: bytes.clone(),
        });
        state.files.insert(
            path.clone(),
            PersistenceFile {
                visible: Some(bytes.clone()),
                durable: Some(bytes),
                pending: Vec::new(),
            },
        );
    } else if state
        .files
        .get(&path)
        .is_some_and(|file| file.visible.is_none())
    {
        state.files.get_mut(&path).unwrap().visible = Some(bytes);
    }
    let sequence = next_sequence(&mut state);
    state.events.push(PersistenceEvent::Open {
        sequence,
        path: path.clone(),
        role: current_connection_role(),
        flags,
    });
    drop(state);
    CALLBACK_SCOPE.with(|current| current.replace(Some(Arc::downgrade(&scope))));
    FileBinding { scope, path }
}

fn take_fault(
    state: &mut PersistenceState,
    path: &str,
    matches: impl Fn(&PersistenceFault) -> bool,
) -> Option<PersistenceFault> {
    let index = state
        .faults
        .iter()
        .position(|armed| path.ends_with(&armed.suffix) && matches(&armed.fault))?;
    state.faults.remove(index).map(|armed| armed.fault)
}

fn record_write(
    binding: &FileBinding,
    offset: i64,
    requested: &[u8],
    accepted: &[u8],
    result: c_int,
) {
    let mut state = binding.scope.state.lock().unwrap();
    let sequence = next_sequence(&mut state);
    if !accepted.is_empty() && offset >= 0 {
        let file = state.files.get_mut(&binding.path).unwrap();
        apply_write(&mut file.visible, offset as usize, accepted);
        file.pending.push(PendingMutation::Write {
            sequence,
            offset: offset as usize,
            bytes: accepted.to_vec(),
        });
    }
    state.events.push(PersistenceEvent::Write {
        sequence,
        path: binding.path.clone(),
        offset: offset.max(0) as u64,
        requested: requested.to_vec(),
        accepted: accepted.to_vec(),
        result,
    });
}

fn record_truncate(binding: &FileBinding, size: i64, result: c_int) {
    let mut state = binding.scope.state.lock().unwrap();
    let sequence = next_sequence(&mut state);
    if result == ffi::SQLITE_OK && size >= 0 {
        let file = state.files.get_mut(&binding.path).unwrap();
        apply_truncate(&mut file.visible, size as usize);
        file.pending.push(PendingMutation::Truncate {
            size: size as usize,
        });
    }
    state.events.push(PersistenceEvent::Truncate {
        sequence,
        path: binding.path.clone(),
        size: size.max(0) as u64,
        result,
    });
}

fn record_sync(binding: &FileBinding, flags: c_int, result: c_int) {
    let mut state = binding.scope.state.lock().unwrap();
    let sequence = next_sequence(&mut state);
    if result == ffi::SQLITE_OK {
        let file = state.files.get_mut(&binding.path).unwrap();
        for mutation in std::mem::take(&mut file.pending) {
            match mutation {
                PendingMutation::Write { offset, bytes, .. } => {
                    apply_write(&mut file.durable, offset, &bytes);
                }
                PendingMutation::Truncate { size } => {
                    apply_truncate(&mut file.durable, size);
                }
            }
        }
    }
    state.events.push(PersistenceEvent::Sync {
        sequence,
        path: binding.path.clone(),
        flags,
        result,
    });
}

fn record_callback_for_scope(
    scope: &PersistenceInner,
    name: &'static str,
    value: Vec<u8>,
    domain_owned: bool,
) {
    let mut state = scope.state.lock().unwrap();
    let sequence = next_sequence(&mut state);
    state.events.push(PersistenceEvent::Callback {
        sequence,
        name: name.to_string(),
        value,
        domain_owned,
    });
}

fn record_callback(name: &'static str, value: Vec<u8>, domain_owned: bool) {
    let scope = CALLBACK_SCOPE
        .try_with(|current| current.borrow().as_ref().and_then(Weak::upgrade))
        .ok()
        .flatten();
    let Some(scope) = scope else { return };
    record_callback_for_scope(&scope, name, value, domain_owned);
}

fn ambient_callback_sabotage() -> bool {
    CALLBACK_SCOPE
        .try_with(|current| {
            current
                .borrow()
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|scope| scope.ambient_callbacks.load(Ordering::SeqCst))
        })
        .unwrap_or(false)
}

/// The shim's per-file state: SQLite allocates `szOsFile` bytes, we use the
/// front for this header and hand the tail to the real VFS as its file.
#[repr(C)]
struct ShimFile {
    base: ffi::sqlite3_file,
    real: *mut ffi::sqlite3_file,
    binding: *mut FileBinding,
}

struct FileBinding {
    scope: Arc<PersistenceInner>,
    path: String,
}

unsafe fn real_file(file: *mut ffi::sqlite3_file) -> *mut ffi::sqlite3_file {
    (*file.cast::<ShimFile>()).real
}

unsafe fn file_binding(file: *mut ffi::sqlite3_file) -> Option<&'static FileBinding> {
    (*file.cast::<ShimFile>()).binding.as_ref()
}

unsafe fn real_vfs(vfs: *mut ffi::sqlite3_vfs) -> *mut ffi::sqlite3_vfs {
    (*vfs).pAppData.cast()
}

unsafe fn uses_host_callbacks(vfs: *mut ffi::sqlite3_vfs) -> bool {
    (*vfs).zName == HOST_VFS_NAME.as_ptr()
}

macro_rules! file_delegate {
    ($file:ident, $method:ident $(, $arg:expr)*) => {{
        let real = real_file($file);
        ((*(*real).pMethods).$method.expect("real io method"))(real $(, $arg)*)
    }};
}

macro_rules! vfs_delegate {
    ($vfs:ident, $method:ident $(, $arg:expr)*) => {{
        let real = real_vfs($vfs);
        ((*real).$method.expect("real vfs method"))(real $(, $arg)*)
    }};
}

unsafe extern "C" fn shim_close(file: *mut ffi::sqlite3_file) -> c_int {
    let result = file_delegate!(file, xClose);
    let shim = file.cast::<ShimFile>();
    if !(*shim).binding.is_null() {
        drop(Box::from_raw((*shim).binding));
        (*shim).binding = std::ptr::null_mut();
    }
    result
}
unsafe extern "C" fn shim_read(
    file: *mut ffi::sqlite3_file,
    buf: *mut c_void,
    amt: c_int,
    offset: i64,
) -> c_int {
    file_delegate!(file, xRead, buf, amt, offset)
}
unsafe extern "C" fn shim_write(
    file: *mut ffi::sqlite3_file,
    buf: *const c_void,
    amt: c_int,
    offset: i64,
) -> c_int {
    if write_fault_armed() {
        return ffi::SQLITE_IOERR;
    }
    let requested = if amt <= 0 {
        &[][..]
    } else {
        std::slice::from_raw_parts(buf.cast::<u8>(), amt as usize)
    };
    let Some(binding) = file_binding(file) else {
        return file_delegate!(file, xWrite, buf, amt, offset);
    };
    let fault = {
        let mut state = binding.scope.state.lock().unwrap();
        take_fault(&mut state, &binding.path, |fault| {
            matches!(
                fault,
                PersistenceFault::WriteIoErr | PersistenceFault::ShortWrite { .. }
            )
        })
    };
    match fault {
        Some(PersistenceFault::WriteIoErr) => {
            record_write(binding, offset, requested, &[], ffi::SQLITE_IOERR_WRITE);
            ffi::SQLITE_IOERR_WRITE
        }
        Some(PersistenceFault::ShortWrite { accepted }) => {
            let accepted = accepted.min(requested.len());
            let result = if accepted == 0 {
                ffi::SQLITE_OK
            } else {
                file_delegate!(file, xWrite, buf, accepted as c_int, offset)
            };
            if result != ffi::SQLITE_OK {
                record_write(binding, offset, requested, &[], result);
                return result;
            }
            record_write(
                binding,
                offset,
                requested,
                &requested[..accepted],
                ffi::SQLITE_IOERR_WRITE,
            );
            ffi::SQLITE_IOERR_WRITE
        }
        None => {
            let result = file_delegate!(file, xWrite, buf, amt, offset);
            let accepted = if result == ffi::SQLITE_OK {
                requested
            } else {
                &[]
            };
            record_write(binding, offset, requested, accepted, result);
            result
        }
        Some(_) => unreachable!("fault kind was filtered"),
    }
}
unsafe extern "C" fn shim_truncate(file: *mut ffi::sqlite3_file, size: i64) -> c_int {
    let Some(binding) = file_binding(file) else {
        return file_delegate!(file, xTruncate, size);
    };
    let fault = {
        let mut state = binding.scope.state.lock().unwrap();
        take_fault(&mut state, &binding.path, |fault| {
            matches!(fault, PersistenceFault::TruncateIoErr)
        })
    };
    let result = if fault.is_some() {
        ffi::SQLITE_IOERR_TRUNCATE
    } else {
        file_delegate!(file, xTruncate, size)
    };
    record_truncate(binding, size, result);
    result
}
unsafe extern "C" fn shim_sync(file: *mut ffi::sqlite3_file, flags: c_int) -> c_int {
    let Some(binding) = file_binding(file) else {
        return file_delegate!(file, xSync, flags);
    };
    let fault = {
        let mut state = binding.scope.state.lock().unwrap();
        take_fault(&mut state, &binding.path, |fault| {
            matches!(fault, PersistenceFault::SyncIoErr)
        })
    };
    let result = if fault.is_some() {
        ffi::SQLITE_IOERR_FSYNC
    } else {
        file_delegate!(file, xSync, flags)
    };
    record_sync(binding, flags, result);
    result
}
unsafe extern "C" fn shim_file_size(file: *mut ffi::sqlite3_file, size: *mut i64) -> c_int {
    file_delegate!(file, xFileSize, size)
}
unsafe extern "C" fn shim_lock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    file_delegate!(file, xLock, level)
}
unsafe extern "C" fn shim_unlock(file: *mut ffi::sqlite3_file, level: c_int) -> c_int {
    file_delegate!(file, xUnlock, level)
}
unsafe extern "C" fn shim_check_reserved_lock(
    file: *mut ffi::sqlite3_file,
    out: *mut c_int,
) -> c_int {
    file_delegate!(file, xCheckReservedLock, out)
}
unsafe extern "C" fn shim_file_control(
    file: *mut ffi::sqlite3_file,
    op: c_int,
    arg: *mut c_void,
) -> c_int {
    file_delegate!(file, xFileControl, op, arg)
}
unsafe extern "C" fn shim_sector_size(file: *mut ffi::sqlite3_file) -> c_int {
    file_delegate!(file, xSectorSize)
}
unsafe extern "C" fn shim_device_characteristics(file: *mut ffi::sqlite3_file) -> c_int {
    file_delegate!(file, xDeviceCharacteristics)
}
unsafe extern "C" fn shim_shm_map(
    file: *mut ffi::sqlite3_file,
    region: c_int,
    size: c_int,
    extend: c_int,
    out: *mut *mut c_void,
) -> c_int {
    file_delegate!(file, xShmMap, region, size, extend, out)
}
unsafe extern "C" fn shim_shm_lock(
    file: *mut ffi::sqlite3_file,
    offset: c_int,
    count: c_int,
    flags: c_int,
) -> c_int {
    file_delegate!(file, xShmLock, offset, count, flags)
}
unsafe extern "C" fn shim_shm_barrier(file: *mut ffi::sqlite3_file) {
    file_delegate!(file, xShmBarrier)
}
unsafe extern "C" fn shim_shm_unmap(file: *mut ffi::sqlite3_file, delete_flag: c_int) -> c_int {
    file_delegate!(file, xShmUnmap, delete_flag)
}
unsafe extern "C" fn shim_fetch(
    file: *mut ffi::sqlite3_file,
    offset: i64,
    amt: c_int,
    out: *mut *mut c_void,
) -> c_int {
    file_delegate!(file, xFetch, offset, amt, out)
}
unsafe extern "C" fn shim_unfetch(
    file: *mut ffi::sqlite3_file,
    offset: i64,
    page: *mut c_void,
) -> c_int {
    file_delegate!(file, xUnfetch, offset, page)
}

static SHIM_IO_METHODS: ffi::sqlite3_io_methods = ffi::sqlite3_io_methods {
    iVersion: 3,
    xClose: Some(shim_close),
    xRead: Some(shim_read),
    xWrite: Some(shim_write),
    xTruncate: Some(shim_truncate),
    xSync: Some(shim_sync),
    xFileSize: Some(shim_file_size),
    xLock: Some(shim_lock),
    xUnlock: Some(shim_unlock),
    xCheckReservedLock: Some(shim_check_reserved_lock),
    xFileControl: Some(shim_file_control),
    xSectorSize: Some(shim_sector_size),
    xDeviceCharacteristics: Some(shim_device_characteristics),
    xShmMap: Some(shim_shm_map),
    xShmLock: Some(shim_shm_lock),
    xShmBarrier: Some(shim_shm_barrier),
    xShmUnmap: Some(shim_shm_unmap),
    xFetch: Some(shim_fetch),
    xUnfetch: Some(shim_unfetch),
};

unsafe extern "C" fn shim_open(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    file: *mut ffi::sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    let real = real_vfs(vfs);
    let shim = file.cast::<ShimFile>();
    let inner = file.cast::<u8>().add(size_of::<ShimFile>()).cast();
    (*shim).base.pMethods = std::ptr::null();
    (*shim).real = inner;
    (*shim).binding = std::ptr::null_mut();
    let open = (*real).xOpen.expect("real vfs xOpen");
    let rc = open(real, name, inner, flags, out_flags);
    if !(*inner).pMethods.is_null() {
        (*shim).base.pMethods = &SHIM_IO_METHODS;
    }
    if rc == ffi::SQLITE_OK && !name.is_null() {
        let text = CStr::from_ptr(name).to_string_lossy();
        let path = PathBuf::from(text.as_ref());
        if let Some((scope, relative)) = scope_for_path(&path) {
            (*shim).binding = Box::into_raw(Box::new(bind_persistence_file(
                scope, relative, &path, flags,
            )));
        }
    }
    rc
}
unsafe extern "C" fn shim_delete(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    sync_dir: c_int,
) -> c_int {
    let result = vfs_delegate!(vfs, xDelete, name, sync_dir);
    if !name.is_null() {
        let text = CStr::from_ptr(name).to_string_lossy();
        let path = PathBuf::from(text.as_ref());
        if let Some((scope, relative)) = scope_for_path(&path) {
            let mut state = scope.state.lock().unwrap();
            let sequence = next_sequence(&mut state);
            if result == ffi::SQLITE_OK {
                if let Some(file) = state.files.get_mut(&relative) {
                    file.visible = None;
                    file.pending.clear();
                    // S5a models the completed SQLite VFS operation. S5b adds
                    // the parent-directory barrier that can lose this delete.
                    file.durable = None;
                }
            }
            state.events.push(PersistenceEvent::Delete {
                sequence,
                path: relative,
                sync_dir: sync_dir != 0,
                result,
            });
        }
    }
    result
}
unsafe extern "C" fn shim_access(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    vfs_delegate!(vfs, xAccess, name, flags, out)
}
unsafe extern "C" fn shim_full_pathname(
    vfs: *mut ffi::sqlite3_vfs,
    name: *const c_char,
    length: c_int,
    out: *mut c_char,
) -> c_int {
    vfs_delegate!(vfs, xFullPathname, name, length, out)
}
unsafe extern "C" fn shim_randomness(
    vfs: *mut ffi::sqlite3_vfs,
    length: c_int,
    out: *mut c_char,
) -> c_int {
    if uses_host_callbacks(vfs)
        && crate::asyncrt::simulation_active()
        && !ambient_callback_sabotage()
    {
        if length <= 0 {
            return 0;
        }
        let bytes = std::slice::from_raw_parts_mut(out.cast::<u8>(), length as usize);
        crate::asyncrt::rng("sqlite").fill_bytes(bytes);
        record_callback("randomness", bytes.to_vec(), true);
        return length;
    }
    let result = vfs_delegate!(vfs, xRandomness, length, out);
    if uses_host_callbacks(vfs) && length > 0 && result > 0 {
        let bytes = std::slice::from_raw_parts(out.cast::<u8>(), result.min(length) as usize);
        record_callback("randomness", bytes.to_vec(), false);
    }
    result
}
unsafe extern "C" fn shim_sleep(vfs: *mut ffi::sqlite3_vfs, microseconds: c_int) -> c_int {
    if uses_host_callbacks(vfs)
        && crate::asyncrt::simulation_active()
        && !ambient_callback_sabotage()
    {
        let microseconds = microseconds.max(0) as u64;
        let wait = Duration::from_millis(microseconds.div_ceil(1_000));
        crate::asyncrt::block_on(async move { crate::asyncrt::sleep(wait).await });
        let result = microseconds.min(c_int::MAX as u64) as c_int;
        record_callback("sleep", result.to_le_bytes().to_vec(), true);
        return result;
    }
    let result = vfs_delegate!(vfs, xSleep, microseconds);
    if uses_host_callbacks(vfs) {
        record_callback("sleep", result.to_le_bytes().to_vec(), false);
    }
    result
}
unsafe extern "C" fn shim_current_time(vfs: *mut ffi::sqlite3_vfs, out: *mut f64) -> c_int {
    if uses_host_callbacks(vfs)
        && crate::asyncrt::simulation_active()
        && !ambient_callback_sabotage()
    {
        *out = crate::asyncrt::wall_ms() as f64 / 86_400_000.0 + 2_440_587.5;
        record_callback(
            "current_time",
            (*out).to_bits().to_le_bytes().to_vec(),
            true,
        );
        return ffi::SQLITE_OK;
    }
    let result = vfs_delegate!(vfs, xCurrentTime, out);
    if uses_host_callbacks(vfs) && result == ffi::SQLITE_OK {
        record_callback(
            "current_time",
            (*out).to_bits().to_le_bytes().to_vec(),
            false,
        );
    }
    result
}
unsafe extern "C" fn shim_get_last_error(
    vfs: *mut ffi::sqlite3_vfs,
    length: c_int,
    out: *mut c_char,
) -> c_int {
    vfs_delegate!(vfs, xGetLastError, length, out)
}
unsafe extern "C" fn shim_current_time_int64(vfs: *mut ffi::sqlite3_vfs, out: *mut i64) -> c_int {
    if uses_host_callbacks(vfs)
        && crate::asyncrt::simulation_active()
        && !ambient_callback_sabotage()
    {
        // SQLite expresses this callback as Julian-day milliseconds.
        *out = crate::asyncrt::wall_ms().saturating_add(210_866_760_000_000);
        record_callback("current_time_int64", (*out).to_le_bytes().to_vec(), true);
        return ffi::SQLITE_OK;
    }
    let result = vfs_delegate!(vfs, xCurrentTimeInt64, out);
    if uses_host_callbacks(vfs) && result == ffi::SQLITE_OK {
        record_callback("current_time_int64", (*out).to_le_bytes().to_vec(), false);
    }
    result
}

fn install() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // SAFETY: the default VFS outlives the process; the shim is leaked so
        // SQLite may hold it forever. Registration is not made the default,
        // so only connections opened by name route through the shim.
        unsafe {
            let real = ffi::sqlite3_vfs_find(std::ptr::null());
            assert!(!real.is_null(), "no default SQLite VFS");
            for name in [FAULT_VFS_NAME, HOST_VFS_NAME] {
                let vfs = Box::leak(Box::new(ffi::sqlite3_vfs {
                    iVersion: 2,
                    szOsFile: (*real).szOsFile + size_of::<ShimFile>() as c_int,
                    mxPathname: (*real).mxPathname,
                    pNext: std::ptr::null_mut(),
                    zName: name.as_ptr(),
                    pAppData: real.cast(),
                    xOpen: Some(shim_open),
                    xDelete: Some(shim_delete),
                    xAccess: Some(shim_access),
                    xFullPathname: Some(shim_full_pathname),
                    xDlOpen: None,
                    xDlError: None,
                    xDlSym: None,
                    xDlClose: None,
                    xRandomness: Some(shim_randomness),
                    xSleep: Some(shim_sleep),
                    xCurrentTime: Some(shim_current_time),
                    xGetLastError: Some(shim_get_last_error),
                    xCurrentTimeInt64: Some(shim_current_time_int64),
                    xSetSystemCall: None,
                    xGetSystemCall: None,
                    xNextSystemCall: None,
                }));
                assert_eq!(ffi::sqlite3_vfs_register(vfs, 0), ffi::SQLITE_OK);
            }
        }
    });
}

/// Register and return the deterministic host-callback VFS name.
pub(crate) fn host_vfs_name() -> &'static str {
    install();
    HOST_VFS_NAME.to_str().unwrap()
}

/// Open a scripted cell's connection through the host-callback VFS.
pub(crate) fn open_host_database(path: &str) -> rusqlite::Result<rusqlite::Connection> {
    open_host_database_as(path, "scripted")
}

pub(crate) fn open_host_database_as(
    path: &str,
    role: &'static str,
) -> rusqlite::Result<rusqlite::Connection> {
    install();
    with_connection_role(role, || {
        rusqlite::Connection::open_with_flags_and_vfs(
            path,
            rusqlite::OpenFlags::default(),
            HOST_VFS_NAME.to_str().unwrap(),
        )
    })
}

/// Open `path` through the fault-injection VFS.
pub fn open_database(path: &str) -> rusqlite::Result<rusqlite::Connection> {
    install();
    rusqlite::Connection::open_with_flags_and_vfs(
        path,
        rusqlite::OpenFlags::default(),
        FAULT_VFS_NAME.to_str().unwrap(),
    )
}
