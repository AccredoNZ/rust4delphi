//! SSH commands and SFTP transfers for Delphi, with puressh.
//!
//! Each call returns `OK`, `FAILED` or `PANICKED`. A call that does not return
//! `OK` puts its message in `error`. A session belongs to one thread at a time.

use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use puressh::client::{Client, Config, HostKeyPolicy};
use puressh::sftp::{Attrs, FXF_CREAT, FXF_READ, FXF_TRUNC, FXF_WRITE};
use puressh::shared::SharedClient;
use std::ffi::{CStr, c_char};
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::time::Duration;

type Failure = Box<dyn std::error::Error>;

const OK: i32 = 0;
const FAILED: i32 = 1;
const PANICKED: i32 = 2;

/// The bytes of one SFTP read or write request.
const CHUNK: usize = 32 * 1024;
const TIMEOUT: Duration = Duration::from_secs(20);

/// Bytes that Rust allocates and `ssh_buffer_free` releases.
#[repr(C)]
pub struct Buffer {
    data: *mut u8,
    len: usize,
}

impl Buffer {
    fn new(bytes: Vec<u8>) -> Self {
        let bytes = Box::into_raw(bytes.into_boxed_slice());
        Self {
            len: bytes.len(),
            data: bytes.cast(),
        }
    }
}

/// # Safety
/// `buffer` must be empty or hold bytes from this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_buffer_free(buffer: *mut Buffer) {
    // SAFETY: the caller passes a valid buffer, which this call empties.
    unsafe {
        let Buffer { data, len } = ptr::replace(
            buffer,
            Buffer {
                data: ptr::null_mut(),
                len: 0,
            },
        );
        if !data.is_null() {
            drop(Box::from_raw(ptr::slice_from_raw_parts_mut(data, len)));
        }
    }
}

/// Runs `work` and keeps its errors and panics inside Rust.
///
/// # Safety
/// `error` must point to an empty buffer.
unsafe fn guard(error: *mut Buffer, work: impl FnOnce() -> Result<(), Failure>) -> i32 {
    let (status, message) = match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(())) => return OK,
        Ok(Err(failure)) => (FAILED, failure.to_string()),
        Err(_) => (PANICKED, "Rust panic".to_owned()),
    };
    // SAFETY: the caller passes an empty buffer.
    unsafe { error.write(Buffer::new(message.into_bytes())) };
    status
}

/// # Safety
/// `text` must point to a NUL-terminated string that outlives the result.
unsafe fn utf8<'a>(text: *const c_char) -> Result<&'a str, Failure> {
    // SAFETY: the caller upholds the contract of `CStr::from_ptr`.
    Ok(unsafe { CStr::from_ptr(text) }.to_str()?)
}

/// Connects, checks the host key against `fingerprint` and signs in.
///
/// `fingerprint` has the `SHA256:` form that `ssh-keygen -lf` prints.
///
/// # Safety
/// The strings must be NUL-terminated. `session` receives a session that
/// `ssh_disconnect` frees. `error` must point to an empty buffer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_connect(
    host: *const c_char,
    port: u16,
    user: *const c_char,
    password: *const c_char,
    fingerprint: *const c_char,
    session: *mut *mut SharedClient,
    error: *mut Buffer,
) -> i32 {
    // SAFETY: the caller upholds the contract above.
    unsafe {
        guard(error, || {
            let encoded = utf8(fingerprint)?
                .strip_prefix("SHA256:")
                .ok_or("the fingerprint does not start with SHA256:")?;
            let hash = STANDARD_NO_PAD
                .decode(encoded)?
                .try_into()
                .map_err(|_| "the fingerprint does not have 32 bytes")?;
            let mut config =
                Config::new(HostKeyPolicy::AcceptFingerprint(hash)).with_timeout(TIMEOUT);
            // puressh offers only post-quantum key exchange without this list.
            config.algorithms.kex_algorithms = Some(vec![
                "mlkem768x25519-sha256".into(),
                "curve25519-sha256".into(),
            ]);
            let mut client = Client::connect((utf8(host)?, port), config)?;
            client.authenticate_password(utf8(user)?, utf8(password)?)?;
            session.write(Box::into_raw(Box::new(SharedClient::from(client))));
            Ok(())
        })
    }
}

/// # Safety
/// `session` must come from `ssh_connect` and must not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_disconnect(session: *mut SharedClient) {
    // SAFETY: the caller passes a live session.
    drop(unsafe { Box::from_raw(session) });
}

type Finished = (Option<i32>, Vec<u8>, Vec<u8>);

/// Runs a command and reads its two outputs at the same time, because a full
/// output that nothing reads stops the other one.
fn run(client: &SharedClient, command: &str) -> Result<Finished, Failure> {
    let mut stream = client.exec_stream(command)?;
    stream.send_eof()?;
    let channel = stream.channel_id();
    let (mut output, mut errors) = (Vec::new(), Vec::new());
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| -> std::io::Result<()> {
            let mut block = [0; 4096];
            loop {
                match client.channel_recv_stderr(channel, &mut block)? {
                    0 => return Ok(()),
                    length => errors.extend_from_slice(&block[..length]),
                }
            }
        });
        stream.read_to_end(&mut output)?;
        reader.join().map_err(|_| "the stderr reader panicked")??;
        Ok::<_, Failure>(())
    })?;
    let status = stream.wait_exit_status(Some(TIMEOUT));
    Ok((status, output, errors))
}

/// Runs a command. `exit_status` is -1 when the server sends none.
///
/// # Safety
/// `session` must be live, `command` NUL-terminated and the buffers empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_exec(
    session: *mut SharedClient,
    command: *const c_char,
    exit_status: *mut i32,
    stdout: *mut Buffer,
    stderr: *mut Buffer,
    error: *mut Buffer,
) -> i32 {
    // SAFETY: the caller upholds the contract above.
    unsafe {
        guard(error, || {
            let (status, output, errors) = run(&*session, utf8(command)?)?;
            exit_status.write(status.unwrap_or(-1));
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned().into_bytes();
            stdout.write(Buffer::new(text(&output)));
            stderr.write(Buffer::new(text(&errors)));
            Ok(())
        })
    }
}

/// Lists a remote directory as one name on each line.
///
/// # Safety
/// `session` must be live, `path` NUL-terminated and the buffers empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_list(
    session: *mut SharedClient,
    path: *const c_char,
    names: *mut Buffer,
    error: *mut Buffer,
) -> i32 {
    // SAFETY: the caller upholds the contract above.
    unsafe {
        guard(error, || {
            let mut sftp = (*session).sftp()?;
            let handle = sftp.opendir(utf8(path)?.as_bytes())?;
            let mut found = Vec::new();
            while let Some(entries) = sftp.readdir(&handle)? {
                found.extend(
                    entries
                        .into_iter()
                        .map(|entry| String::from_utf8_lossy(&entry.filename).into_owned())
                        .filter(|name| name != "." && name != ".."),
                );
            }
            sftp.close(&handle)?;
            names.write(Buffer::new(found.join("\n").into_bytes()));
            Ok(())
        })
    }
}

/// Writes `length` bytes to a remote file, and replaces an existing file.
///
/// # Safety
/// `session` must be live, `path` NUL-terminated, `data` readable for `length`
/// bytes and `error` empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_upload(
    session: *mut SharedClient,
    path: *const c_char,
    data: *const u8,
    length: usize,
    error: *mut Buffer,
) -> i32 {
    // SAFETY: the caller upholds the contract above.
    unsafe {
        guard(error, || {
            let source: &[u8] = if length == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(data, length)
            };
            let mut sftp = (*session).sftp()?;
            let flags = FXF_WRITE | FXF_CREAT | FXF_TRUNC;
            let handle = sftp.open(utf8(path)?.as_bytes(), flags, Attrs::default())?;
            for (index, block) in source.chunks(CHUNK).enumerate() {
                sftp.write(&handle, (index * CHUNK) as u64, block)?;
            }
            sftp.close(&handle)?;
            Ok(())
        })
    }
}

/// Reads a whole remote file into memory.
///
/// # Safety
/// `session` must be live, `path` NUL-terminated and the buffers empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_download(
    session: *mut SharedClient,
    path: *const c_char,
    data: *mut Buffer,
    error: *mut Buffer,
) -> i32 {
    // SAFETY: the caller upholds the contract above.
    unsafe {
        guard(error, || {
            let mut sftp = (*session).sftp()?;
            let handle = sftp.open(utf8(path)?.as_bytes(), FXF_READ, Attrs::default())?;
            let mut bytes = Vec::new();
            loop {
                let block = sftp.read(&handle, bytes.len() as u64, CHUNK as u32)?;
                if block.is_empty() {
                    break;
                }
                bytes.extend_from_slice(&block);
            }
            sftp.close(&handle)?;
            data.write(Buffer::new(bytes));
            Ok(())
        })
    }
}

/// Removes a remote file.
///
/// # Safety
/// `session` must be live, `path` NUL-terminated and `error` empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ssh_remove(
    session: *mut SharedClient,
    path: *const c_char,
    error: *mut Buffer,
) -> i32 {
    // SAFETY: the caller upholds the contract above.
    unsafe {
        guard(error, || {
            (*session).sftp()?.remove(utf8(path)?.as_bytes())?;
            Ok(())
        })
    }
}
