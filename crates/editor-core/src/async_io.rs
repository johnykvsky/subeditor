use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::CoderResult;
use ropey::{Rope, RopeBuilder};

use crate::buffer::TextBuffer;
use crate::document::{SaveJob, SaveTicket};
use crate::encoding::{detect_encoding, EncodingId, LineEnding};
use crate::search::{self, CancellableSearchError, SearchMatch, SearchOptions, MAX_FIND_MATCHES};
use crate::session::SessionJobResult;

const STREAM_CHUNK_BYTES: usize = 256 * 1024;
static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Decoded file payload produced off-thread by the streaming file loader.
#[derive(Debug)]
pub struct LoadedFilePayload {
    pub buffer: TextBuffer,
    pub encoding: EncodingId,
    pub line_ending: LineEnding,
    pub had_decode_errors: bool,
    pub disk_size_bytes: u64,
    pub mtime: Option<SystemTime>,
    pub detected_indent: Option<(bool, usize)>,
    pub head_sample: String,
    /// The file mixes `LF`, `CRLF` or `CR`; saving writes `line_ending` everywhere.
    pub mixed_line_endings: bool,
}

#[derive(Debug, Clone)]
pub enum LoadFailure {
    NotFound,
    Cancelled,
    Error(String),
}

impl From<LoadFailure> for io::Error {
    fn from(f: LoadFailure) -> Self {
        match f {
            LoadFailure::NotFound => io::Error::from(io::ErrorKind::NotFound),
            LoadFailure::Cancelled => io::Error::new(io::ErrorKind::Interrupted, "load cancelled"),
            LoadFailure::Error(e) => io::Error::other(e),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsyncLoadKind {
    InitialOpen,
    Reload,
    ReopenWithEncoding(EncodingId),
}

#[derive(Debug, Clone)]
pub struct SavedFileMeta {
    pub bytes_written: u64,
    pub mtime: Option<SystemTime>,
    pub had_unrepresentable: bool,
}

/// Asynchronous background completion/progress notifications delivered back to `EditorState`.
#[derive(Debug)]
pub enum AsyncEvent {
    FileLoadProgress {
        doc_id: u64,
        request_id: u64,
        bytes_read: u64,
        total_bytes: u64,
    },
    FileLoaded {
        doc_id: u64,
        request_id: u64,
        path: PathBuf,
        kind: AsyncLoadKind,
        outcome: Result<LoadedFilePayload, LoadFailure>,
    },
    FileSaved {
        doc_id: u64,
        ticket: SaveTicket,
        result: Result<SavedFileMeta, String>,
    },
    SessionSaved(SessionJobResult),
    /// Modification times of open files, as `(doc_id, mtime)`: `None` when the file doesn't
    /// exist. Files that can't be checked are left out.
    DiskMtimes(Vec<(u64, Option<SystemTime>)>),
    SearchCompleted {
        generation: u64,
        doc_id: u64,
        doc_version: u64,
        result: Result<Vec<SearchMatch>, String>,
    },
    SmartHighlightsCompleted {
        generation: u64,
        doc_id: u64,
        doc_version: u64,
        selection: (usize, usize),
        matches: Vec<SearchMatch>,
    },
}

pub type AsyncSink = Arc<dyn Fn(AsyncEvent) + Send + Sync>;

/// Stateful cross-chunk EOL detector & `\r\n` / `\r` -> `\n` normalizer feeding a `RopeBuilder`.
struct StreamingEolNormalizer {
    builder: RopeBuilder,
    pending_cr: bool,
    crlf: usize,
    lf: usize,
    cr: usize,
    scratch: String,
}

impl StreamingEolNormalizer {
    fn new() -> Self {
        Self {
            builder: RopeBuilder::new(),
            pending_cr: false,
            crlf: 0,
            lf: 0,
            cr: 0,
            scratch: String::new(),
        }
    }

    fn feed(&mut self, mut chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        if self.pending_cr {
            self.pending_cr = false;
            if let Some(rest) = chunk.strip_prefix('\n') {
                self.crlf += 1;
                chunk = rest;
                if chunk.is_empty() {
                    return;
                }
            } else {
                self.cr += 1;
            }
        }

        let bytes = chunk.as_bytes();
        if !bytes.contains(&b'\r') {
            // Zero-copy fast path for pure LF / no-CR chunks
            self.lf += bytecount_lf(bytes);
            self.builder.append(chunk);
            return;
        }

        self.scratch.clear();
        self.scratch.reserve(chunk.len());
        let mut chars = chunk.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' {
                match chars.peek().copied() {
                    Some('\n') => {
                        chars.next();
                        self.crlf += 1;
                    }
                    Some(_) => {
                        self.cr += 1;
                    }
                    None => {
                        // Defer deciding CRLF vs lone CR until next chunk (or finish)
                        self.pending_cr = true;
                    }
                }
                self.scratch.push('\n');
            } else {
                if c == '\n' {
                    self.lf += 1;
                }
                self.scratch.push(c);
            }
        }
        self.builder.append(&self.scratch);
    }

    /// The text, its most common line ending, and whether it uses more than one kind.
    fn finish(mut self, default_eol: LineEnding) -> (Rope, LineEnding, bool) {
        if self.pending_cr {
            self.cr += 1;
        }
        let kinds = [self.crlf, self.lf, self.cr];
        let mixed = kinds.iter().filter(|&&n| n > 0).count() > 1;
        let detected = if self.crlf == 0 && self.lf == 0 && self.cr == 0 {
            default_eol
        } else if self.crlf >= self.lf && self.crlf >= self.cr {
            LineEnding::Crlf
        } else if self.lf >= self.cr {
            LineEnding::Lf
        } else {
            LineEnding::Cr
        };
        (self.builder.finish(), detected, mixed)
    }
}

#[inline]
fn bytecount_lf(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

/// Stream-load, decode, normalize EOLs, and build a `TextBuffer` directly from disk in 256 KB chunks.
/// Peak memory is `O(Rope)` rather than `3 × file_size`, and supports mid-load cancellation + progress.
pub fn load_file_streaming<F>(
    path: &Path,
    forced_encoding: Option<EncodingId>,
    fallback_encoding: EncodingId,
    default_eol: LineEnding,
    large_file_threshold_mb: u64,
    detect_indent: bool,
    cancel: &AtomicBool,
    on_progress: F,
) -> Result<LoadedFilePayload, LoadFailure>
where
    F: FnMut(u64, u64),
{
    load_file_streaming_chunked(
        path,
        forced_encoding,
        fallback_encoding,
        default_eol,
        large_file_threshold_mb,
        detect_indent,
        STREAM_CHUNK_BYTES,
        cancel,
        on_progress,
    )
}

/// `load_file_streaming` reading `chunk_bytes` at a time (small sizes exercise chunk boundaries).
pub(crate) fn load_file_streaming_chunked<F>(
    path: &Path,
    forced_encoding: Option<EncodingId>,
    fallback_encoding: EncodingId,
    default_eol: LineEnding,
    large_file_threshold_mb: u64,
    detect_indent: bool,
    chunk_bytes: usize,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<LoadedFilePayload, LoadFailure>
where
    F: FnMut(u64, u64),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(LoadFailure::Cancelled);
    }

    let mut file = File::open(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            LoadFailure::NotFound
        } else {
            LoadFailure::Error(format!("Failed to open {}: {e}", path.display()))
        }
    })?;

    let meta = file
        .metadata()
        .map_err(|e| LoadFailure::Error(format!("Failed to stat {}: {e}", path.display())))?;
    let total_bytes = meta.len();
    let mtime = meta.modified().ok();

    // The BOM is recognised in the first chunk, so it must fit (4 bytes for UTF-32)
    let chunk_bytes = chunk_bytes.max(4);
    let mut raw_buf = vec![0u8; chunk_bytes];
    let first_n = read_full_chunk(&mut file, &mut raw_buf)
        .map_err(|e| LoadFailure::Error(format!("Read error: {e}")))?;

    if cancel.load(Ordering::Relaxed) {
        return Err(LoadFailure::Cancelled);
    }

    let first_slice = &raw_buf[..first_n];
    let initial_enc =
        forced_encoding.unwrap_or_else(|| detect_encoding(first_slice, fallback_encoding));

    match stream_decode_with_encoding(
        &mut file,
        first_slice,
        total_bytes,
        initial_enc,
        forced_encoding.is_none() && initial_enc == EncodingId::Utf8,
        default_eol,
        chunk_bytes,
        cancel,
        &mut on_progress,
    )? {
        StreamDecodeAttempt::Completed {
            rope,
            line_ending,
            mixed_eol,
            had_errors,
            bytes_read,
        } => Ok(finalize_loaded_payload(
            rope,
            initial_enc,
            line_ending,
            mixed_eol,
            had_errors,
            bytes_read.max(total_bytes),
            mtime,
            large_file_threshold_mb,
            detect_indent,
        )),
        StreamDecodeAttempt::FallbackFromUtf8 { bad_chunk } => {
            // An auto-detected UTF-8 file had pure ASCII in the first 256 KB and legacy bytes later.
            // Guess the legacy encoding via `chardetng` and re-stream cleanly from byte 0.
            let mut detector = EncodingDetector::new(Iso2022JpDetection::Allow);
            detector.feed(&bad_chunk, true);
            let guessed = detector.guess(None, Utf8Detection::Deny);
            let retry_enc = EncodingId::ALL
                .iter()
                .copied()
                .find(|e| {
                    !matches!(
                        e,
                        EncodingId::Utf8
                            | EncodingId::Utf8Bom
                            | EncodingId::Utf16LeBom
                            | EncodingId::Utf16BeBom
                    ) && e.to_encoding_rs() == Some(guessed)
                })
                .unwrap_or(fallback_encoding);

            file.seek(SeekFrom::Start(0))
                .map_err(|e| LoadFailure::Error(format!("Seek error: {e}")))?;
            let retry_first = read_full_chunk(&mut file, &mut raw_buf)
                .map_err(|e| LoadFailure::Error(format!("Read error: {e}")))?;

            match stream_decode_with_encoding(
                &mut file,
                &raw_buf[..retry_first],
                total_bytes,
                retry_enc,
                false,
                default_eol,
                chunk_bytes,
                cancel,
                &mut on_progress,
            )? {
                StreamDecodeAttempt::Completed {
                    rope,
                    line_ending,
                    mixed_eol,
                    had_errors,
                    bytes_read,
                } => Ok(finalize_loaded_payload(
                    rope,
                    retry_enc,
                    line_ending,
                    mixed_eol,
                    had_errors,
                    bytes_read.max(total_bytes),
                    mtime,
                    large_file_threshold_mb,
                    detect_indent,
                )),
                StreamDecodeAttempt::FallbackFromUtf8 { .. } => unreachable!(),
            }
        }
    }
}

pub(crate) fn finalize_loaded_payload(
    rope: Rope,
    encoding: EncodingId,
    line_ending: LineEnding,
    mixed_line_endings: bool,
    had_decode_errors: bool,
    disk_size_bytes: u64,
    mtime: Option<SystemTime>,
    large_file_threshold_mb: u64,
    detect_indent: bool,
) -> LoadedFilePayload {
    let buffer = TextBuffer::from_rope(rope);
    let threshold_bytes = large_file_threshold_mb.saturating_mul(1024 * 1024);
    let is_large = threshold_bytes > 0 && disk_size_bytes >= threshold_bytes;
    let detected_indent = if detect_indent && !is_large {
        buffer.detect_indentation()
    } else {
        None
    };
    let head_sample = buffer.slice_to_string(0, buffer.len_chars().min(2048));
    LoadedFilePayload {
        buffer,
        encoding,
        line_ending,
        had_decode_errors,
        disk_size_bytes,
        mtime,
        detected_indent,
        head_sample,
        mixed_line_endings,
    }
}

enum StreamDecodeAttempt {
    Completed {
        rope: Rope,
        line_ending: LineEnding,
        mixed_eol: bool,
        had_errors: bool,
        bytes_read: u64,
    },
    FallbackFromUtf8 {
        bad_chunk: Vec<u8>,
    },
}

#[allow(clippy::too_many_arguments)]
fn stream_decode_with_encoding<F>(
    file: &mut File,
    first_chunk: &[u8],
    total_bytes: u64,
    enc: EncodingId,
    abort_on_utf8_error: bool,
    default_eol: LineEnding,
    chunk_bytes: usize,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> Result<StreamDecodeAttempt, LoadFailure>
where
    F: FnMut(u64, u64),
{
    let mut norm = StreamingEolNormalizer::new();
    let mut had_errors = false;
    let mut bytes_read = first_chunk.len() as u64;
    let mut last_progress = Instant::now();

    // Strip BOM prefix on the very first chunk when applicable
    let first_payload = match enc {
        EncodingId::Utf8Bom => first_chunk
            .strip_prefix(&[0xEF, 0xBB, 0xBF])
            .unwrap_or(first_chunk),
        EncodingId::Utf16Le | EncodingId::Utf16LeBom => first_chunk
            .strip_prefix(&[0xFF, 0xFE])
            .unwrap_or(first_chunk),
        EncodingId::Utf16Be | EncodingId::Utf16BeBom => first_chunk
            .strip_prefix(&[0xFE, 0xFF])
            .unwrap_or(first_chunk),
        EncodingId::Utf32Le => first_chunk
            .strip_prefix(&[0xFF, 0xFE, 0x00, 0x00])
            .unwrap_or(first_chunk),
        EncodingId::Utf32Be => first_chunk
            .strip_prefix(&[0x00, 0x00, 0xFE, 0xFF])
            .unwrap_or(first_chunk),
        _ => first_chunk,
    };

    let mut io_buf = vec![0u8; chunk_bytes];

    match enc {
        EncodingId::Utf32Le | EncodingId::Utf32Be => {
            let le = enc == EncodingId::Utf32Le;
            let mut rem = [0u8; 4];
            let mut rem_len = 0usize;
            let mut decoded = String::with_capacity(chunk_bytes / 2);

            decode_utf32_chunk(
                first_payload,
                le,
                &mut rem,
                &mut rem_len,
                &mut decoded,
                &mut had_errors,
            );
            norm.feed(&decoded);

            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(LoadFailure::Cancelled);
                }
                let n = read_full_chunk(file, &mut io_buf)
                    .map_err(|e| LoadFailure::Error(format!("Read error: {e}")))?;
                if n == 0 {
                    break;
                }
                bytes_read += n as u64;
                decoded.clear();
                decode_utf32_chunk(
                    &io_buf[..n],
                    le,
                    &mut rem,
                    &mut rem_len,
                    &mut decoded,
                    &mut had_errors,
                );
                norm.feed(&decoded);
                maybe_emit_progress(bytes_read, total_bytes, &mut last_progress, on_progress);
            }
            if rem_len != 0 {
                had_errors = true;
                norm.feed("\u{FFFD}");
            }
        }
        EncodingId::Iso8859_1 => {
            let mut decoded = String::with_capacity(chunk_bytes);
            decoded.extend(first_payload.iter().map(|&b| b as char));
            norm.feed(&decoded);

            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(LoadFailure::Cancelled);
                }
                let n = read_full_chunk(file, &mut io_buf)
                    .map_err(|e| LoadFailure::Error(format!("Read error: {e}")))?;
                if n == 0 {
                    break;
                }
                bytes_read += n as u64;
                decoded.clear();
                decoded.extend(io_buf[..n].iter().map(|&b| b as char));
                norm.feed(&decoded);
                maybe_emit_progress(bytes_read, total_bytes, &mut last_progress, on_progress);
            }
        }
        other => {
            let rs_enc = other.to_encoding_rs().unwrap_or(encoding_rs::WINDOWS_1252);
            let mut decoder = rs_enc.new_decoder_without_bom_handling();
            let mut decoded = String::with_capacity(chunk_bytes + 32);

            // Peek next chunk so we know whether `first_payload` is already EOF (`is_last = true`)
            let next_n = read_full_chunk(file, &mut io_buf)
                .map_err(|e| LoadFailure::Error(format!("Read error: {e}")))?;

            if !feed_encoding_rs_chunk(
                &mut decoder,
                first_payload,
                next_n == 0,
                abort_on_utf8_error,
                &mut decoded,
                &mut norm,
                &mut had_errors,
            ) {
                return Ok(StreamDecodeAttempt::FallbackFromUtf8 {
                    bad_chunk: first_payload.to_vec(),
                });
            }

            let mut cur_n = next_n;
            while cur_n > 0 {
                if cancel.load(Ordering::Relaxed) {
                    return Err(LoadFailure::Cancelled);
                }
                bytes_read += cur_n as u64;
                let cur_bytes = io_buf[..cur_n].to_vec();
                let following_n = read_full_chunk(file, &mut io_buf)
                    .map_err(|e| LoadFailure::Error(format!("Read error: {e}")))?;
                let is_last = following_n == 0;

                if !feed_encoding_rs_chunk(
                    &mut decoder,
                    &cur_bytes,
                    is_last,
                    abort_on_utf8_error,
                    &mut decoded,
                    &mut norm,
                    &mut had_errors,
                ) {
                    return Ok(StreamDecodeAttempt::FallbackFromUtf8 {
                        bad_chunk: cur_bytes,
                    });
                }

                maybe_emit_progress(bytes_read, total_bytes, &mut last_progress, on_progress);
                cur_n = following_n;
            }
        }
    }

    let (rope, line_ending, mixed_eol) = norm.finish(default_eol);
    Ok(StreamDecodeAttempt::Completed {
        rope,
        line_ending,
        mixed_eol,
        had_errors,
        bytes_read,
    })
}

fn feed_encoding_rs_chunk(
    decoder: &mut encoding_rs::Decoder,
    mut src: &[u8],
    is_last: bool,
    abort_on_error: bool,
    decoded: &mut String,
    norm: &mut StreamingEolNormalizer,
    had_errors: &mut bool,
) -> bool {
    loop {
        decoded.clear();
        decoded.reserve(src.len().max(64));
        let (res, read, chunk_had_errors) = decoder.decode_to_string(src, decoded, is_last);
        if chunk_had_errors {
            if abort_on_error {
                return false;
            }
            *had_errors = true;
        }
        if !decoded.is_empty() {
            norm.feed(decoded);
        }
        src = &src[read..];
        match res {
            CoderResult::InputEmpty => break,
            CoderResult::OutputFull => continue,
        }
    }
    true
}

fn decode_utf32_chunk(
    bytes: &[u8],
    le: bool,
    rem: &mut [u8; 4],
    rem_len: &mut usize,
    out: &mut String,
    had_errors: &mut bool,
) {
    let mut idx = 0usize;
    if *rem_len > 0 {
        while *rem_len < 4 && idx < bytes.len() {
            rem[*rem_len] = bytes[idx];
            *rem_len += 1;
            idx += 1;
        }
        if *rem_len < 4 {
            return; // this chunk didn't complete the unit; keep the bytes for the next one
        }
        {
            let code = if le {
                u32::from_le_bytes(*rem)
            } else {
                u32::from_be_bytes(*rem)
            };
            if let Some(ch) = char::from_u32(code) {
                out.push(ch);
            } else {
                out.push('\u{FFFD}');
                *had_errors = true;
            }
            *rem_len = 0;
        }
    }
    let slice = &bytes[idx..];
    let full_len = (slice.len() / 4) * 4;
    for chunk in slice[..full_len].as_chunks::<4>().0 {
        let arr = [chunk[0], chunk[1], chunk[2], chunk[3]];
        let code = if le {
            u32::from_le_bytes(arr)
        } else {
            u32::from_be_bytes(arr)
        };
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        } else {
            out.push('\u{FFFD}');
            *had_errors = true;
        }
    }
    let leftover = &slice[full_len..];
    rem[..leftover.len()].copy_from_slice(leftover);
    *rem_len = leftover.len();
}

fn read_full_chunk(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0usize;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

fn maybe_emit_progress<F>(
    bytes_read: u64,
    total_bytes: u64,
    last_emit: &mut Instant,
    on_progress: &mut F,
) where
    F: FnMut(u64, u64),
{
    if last_emit.elapsed() >= Duration::from_millis(35) {
        *last_emit = Instant::now();
        on_progress(bytes_read, total_bytes);
    }
}

/// Spawn a non-blocking background file load worker that streams progress & completion via `sink`.
#[allow(clippy::too_many_arguments)]
pub fn spawn_file_load(
    doc_id: u64,
    request_id: u64,
    path: PathBuf,
    kind: AsyncLoadKind,
    forced_encoding: Option<EncodingId>,
    fallback_encoding: EncodingId,
    default_eol: LineEnding,
    large_file_threshold_mb: u64,
    detect_indent: bool,
    cancel: Arc<AtomicBool>,
    sink: AsyncSink,
) {
    thread::spawn(move || {
        let progress_sink = sink.clone();
        let outcome = guard_panic(|| {
            load_file_streaming(
                &path,
                forced_encoding,
                fallback_encoding,
                default_eol,
                large_file_threshold_mb,
                detect_indent,
                &cancel,
                move |bytes_read, total_bytes| {
                    progress_sink(AsyncEvent::FileLoadProgress {
                        doc_id,
                        request_id,
                        bytes_read,
                        total_bytes,
                    });
                },
            )
        })
        .unwrap_or_else(|msg| Err(LoadFailure::Error(format!("Load failed: {msg}"))));
        if matches!(outcome, Err(LoadFailure::Cancelled)) {
            return;
        }
        sink(AsyncEvent::FileLoaded {
            doc_id,
            request_id,
            path,
            kind,
            outcome,
        });
    });
}

/// Stream-encode and write a `ropey::Rope` snapshot to `path` without allocating full-buffer strings.
/// Uses atomic temp-file + `sync_data` + `rename` for regular single-link files, and safe in-place
/// writing for symlinks / hardlinks / restricted directories.
pub fn save_rope_streaming(
    rope: &Rope,
    path: &Path,
    enc: EncodingId,
    eol: LineEnding,
) -> Result<SavedFileMeta, String> {
    let sym_meta = fs::symlink_metadata(path).ok();
    let is_symlink = sym_meta
        .as_ref()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    #[cfg(unix)]
    let has_hardlinks = {
        use std::os::unix::fs::MetadataExt;
        sym_meta.as_ref().map(|m| m.nlink() > 1).unwrap_or(false)
    };
    #[cfg(not(unix))]
    let has_hardlinks = false;

    let existing = fs::metadata(path).ok();

    // Write a sibling temp file and rename it over the original (not for symlinks or hardlinks,
    // and not when the original's owner or extended attributes - ACLs, SELinux label, ... - can't
    // be carried over); otherwise write in place
    let mut temp_target: Option<(PathBuf, File)> = None;
    if !is_symlink && !has_hardlinks {
        if let Some(parent) = path.parent() {
            let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
            let tmp_name = format!(".subnotepad_save_{}_{}.tmp", std::process::id(), seq);
            let tmp_path = parent.join(tmp_name);
            if let Ok(f) = File::create(&tmp_path) {
                let faithful = match existing {
                    // Ownership first: chown clears setuid/setgid bits that chmod then restores
                    Some(ref meta) => {
                        copy_identity(path, meta, &f)
                            && f.set_permissions(meta.permissions()).is_ok()
                    }
                    None => true,
                };
                if faithful {
                    temp_target = Some((tmp_path, f));
                } else {
                    drop(f);
                    let _ = fs::remove_file(&tmp_path);
                }
            }
        }
    }

    let (write_res, final_path_used_tmp) = if let Some((tmp_path, file)) = temp_target {
        let res = stream_rope_into_file(rope, file, enc, eol);
        (res, Some(tmp_path))
    } else {
        let file = File::create(path).map_err(|e| format!("Save failed: {e}"))?;
        let res = stream_rope_into_file(rope, file, enc, eol);
        (res, None)
    };

    match (write_res, final_path_used_tmp) {
        (Ok((bytes_written, had_unrepresentable)), Some(tmp_path)) => {
            if let Err(e) = fs::rename(&tmp_path, path) {
                let _ = fs::remove_file(&tmp_path);
                if e.kind() != io::ErrorKind::PermissionDenied {
                    return Err(format!("Save rename failed: {e}"));
                }
                // The file may be writable but not replaceable (a macOS ACL denying delete, or
                // a sticky directory owned by someone else): write it in place instead.
                let file = File::create(path).map_err(|e| format!("Save failed: {e}"))?;
                let (bytes_written, had_unrepresentable) =
                    stream_rope_into_file(rope, file, enc, eol)
                        .map_err(|e| format!("Save failed: {e}"))?;
                let mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
                return Ok(SavedFileMeta {
                    bytes_written,
                    mtime,
                    had_unrepresentable,
                });
            }
            let mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
            Ok(SavedFileMeta {
                bytes_written,
                mtime,
                had_unrepresentable,
            })
        }
        (Ok((bytes_written, had_unrepresentable)), None) => {
            let mtime = fs::metadata(path).ok().and_then(|m| m.modified().ok());
            Ok(SavedFileMeta {
                bytes_written,
                mtime,
                had_unrepresentable,
            })
        }
        (Err(e), Some(tmp_path)) => {
            let _ = fs::remove_file(&tmp_path);
            Err(format!("Save failed: {e}"))
        }
        (Err(e), None) => Err(format!("Save failed: {e}")),
    }
}

/// Give `tmp` the owner and extended attributes of `original`, so renaming it over the original
/// changes nothing but the contents. `false` when that isn't possible (e.g. the file belongs to
/// another user, or a label can't be set).
#[cfg(unix)]
fn copy_identity(original: &Path, meta: &fs::Metadata, tmp: &File) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(tmp_meta) = tmp.metadata() else {
        return false;
    };
    if (tmp_meta.uid() != meta.uid() || tmp_meta.gid() != meta.gid())
        && std::os::unix::fs::fchown(tmp, Some(meta.uid()), Some(meta.gid())).is_err()
    {
        return false;
    }
    xattrs::copy_all(original, tmp).is_ok()
}

#[cfg(not(unix))]
fn copy_identity(_original: &Path, _meta: &fs::Metadata, _tmp: &File) -> bool {
    true
}

/// Extended attributes via the Linux syscalls; elsewhere there's nothing to copy.
#[cfg(target_os = "linux")]
mod xattrs {
    use std::ffi::{CString, OsStr};
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    /// Call a size-probing xattr getter: first for the size, then into a buffer of that size.
    fn read_sized(mut call: impl FnMut(*mut u8, usize) -> isize) -> io::Result<Vec<u8>> {
        loop {
            let size = call(std::ptr::null_mut(), 0);
            if size < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0u8; size as usize];
            let got = call(buf.as_mut_ptr(), buf.len());
            if got >= 0 {
                buf.truncate(got as usize);
                return Ok(buf);
            }
            let err = io::Error::last_os_error();
            // ERANGE: the value grew between the two calls, so ask again
            if err.raw_os_error() != Some(libc::ERANGE) {
                return Err(err);
            }
        }
    }

    /// Copy every extended attribute of `src` that `dst` doesn't already have with that value.
    pub fn copy_all(src: &Path, dst: &File) -> io::Result<()> {
        let c_src = CString::new(src.as_os_str().as_bytes())?;
        // SAFETY: `c_src` is NUL-terminated and `buf` has room for `len` bytes
        let names = match read_sized(|buf, len| unsafe {
            libc::listxattr(c_src.as_ptr(), buf.cast(), len)
        }) {
            Ok(n) => n,
            Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => return Ok(()),
            Err(e) => return Err(e),
        };
        let fd = dst.as_raw_fd();
        for name in names.split(|&b| b == 0).filter(|n| !n.is_empty()) {
            let c_name = CString::new(name)?;
            // SAFETY: as above; `fd` stays open for the borrow of `dst`
            let value = read_sized(|buf, len| unsafe {
                libc::getxattr(c_src.as_ptr(), c_name.as_ptr(), buf.cast(), len)
            })?;
            let current = read_sized(|buf, len| unsafe {
                libc::fgetxattr(fd, c_name.as_ptr(), buf.cast(), len)
            });
            if current.as_ref().is_ok_and(|v| *v == value) {
                continue; // e.g. an SELinux label the new file already got from its directory
            }
            // SAFETY: `value` is a live buffer of `value.len()` bytes
            let rc = unsafe {
                libc::fsetxattr(fd, c_name.as_ptr(), value.as_ptr().cast(), value.len(), 0)
            };
            if rc != 0 {
                let err = io::Error::last_os_error();
                return Err(io::Error::new(
                    err.kind(),
                    format!("{}: {err}", OsStr::from_bytes(name).to_string_lossy()),
                ));
            }
        }
        Ok(())
    }
}

/// Extended attributes and ACLs on macOS. Keeps Finder tags, colour labels, quarantine flags,
/// resource forks and the file's ACL when saving via atomic rename.
#[cfg(target_os = "macos")]
mod xattrs {
    use std::ffi::CString;
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    /// Call a size-probing xattr getter: first for the size, then into a buffer of that size.
    fn read_sized(mut call: impl FnMut(*mut u8, usize) -> isize) -> io::Result<Vec<u8>> {
        loop {
            let size = call(std::ptr::null_mut(), 0);
            if size < 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0u8; size as usize];
            let got = call(buf.as_mut_ptr(), buf.len());
            if got >= 0 {
                buf.truncate(got as usize);
                return Ok(buf);
            }
            let err = io::Error::last_os_error();
            // ERANGE: the value grew between the two calls, so ask again
            if err.raw_os_error() != Some(libc::ERANGE) {
                return Err(err);
            }
        }
    }

    /// Attributes the system manages itself (e.g. `com.apple.provenance`, SIP's
    /// `com.apple.rootless`) refuse to be set by a normal process. Losing those is expected and
    /// must not turn an atomic save into an in-place one.
    fn is_protected(err: &io::Error) -> bool {
        matches!(
            err.raw_os_error(),
            Some(libc::EPERM) | Some(libc::EACCES) | Some(libc::ENOTSUP)
        )
    }

    /// Copy every extended attribute of `src` that `dst` doesn't already have with that value,
    /// then the ACL. ACLs are not extended attributes on macOS, so they go through `fcopyfile`.
    pub fn copy_all(src: &Path, dst: &File) -> io::Result<()> {
        copy_xattrs(src, dst)?;
        copy_acl(src, dst)
    }

    fn copy_xattrs(src: &Path, dst: &File) -> io::Result<()> {
        let c_src = CString::new(src.as_os_str().as_bytes())?;
        // SAFETY: `c_src` is NUL-terminated and `buf` has room for `len` bytes
        let names = match read_sized(|buf, len| unsafe {
            libc::listxattr(c_src.as_ptr(), buf.cast(), len, 0)
        }) {
            Ok(n) => n,
            Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => return Ok(()),
            Err(e) => return Err(e),
        };
        let fd = dst.as_raw_fd();
        for name in names.split(|&b| b == 0).filter(|n| !n.is_empty()) {
            let c_name = CString::new(name)?;
            // SAFETY: as above; `fd` stays open for the borrow of `dst`
            let value = match read_sized(|buf, len| unsafe {
                libc::getxattr(c_src.as_ptr(), c_name.as_ptr(), buf.cast(), len, 0, 0)
            }) {
                Ok(v) => v,
                // Attribute vanished or is unreadable (e.g. protected); skip it
                Err(_) => continue,
            };
            let current = read_sized(|buf, len| unsafe {
                libc::fgetxattr(fd, c_name.as_ptr(), buf.cast(), len, 0, 0)
            });
            if current.as_ref().is_ok_and(|v| *v == value) {
                continue; // e.g. a quarantine flag the new file already got
            }
            // SAFETY: `value` is a live buffer of `value.len()` bytes
            let rc = unsafe {
                libc::fsetxattr(
                    fd,
                    c_name.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                    0,
                )
            };
            if rc != 0 {
                let err = io::Error::last_os_error();
                if is_protected(&err) {
                    continue;
                }
                return Err(io::Error::new(
                    err.kind(),
                    format!("{}: {err}", String::from_utf8_lossy(name)),
                ));
            }
        }
        Ok(())
    }

    fn copy_acl(src: &Path, dst: &File) -> io::Result<()> {
        let src_file = File::open(src)?;
        // SAFETY: both descriptors are open for the duration of the call; a null state is allowed
        let rc = unsafe {
            libc::fcopyfile(
                src_file.as_raw_fd(),
                dst.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_ACL,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Extended attributes on other Unix systems (BSD, ...) are not carried over.
#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
mod xattrs {
    pub fn copy_all(_src: &std::path::Path, _dst: &std::fs::File) -> std::io::Result<()> {
        Ok(())
    }
}

fn stream_rope_into_file(
    rope: &Rope,
    file: File,
    enc: EncodingId,
    eol: LineEnding,
) -> io::Result<(u64, bool)> {
    let mut writer = BufWriter::with_capacity(64 * 1024, file);
    let mut bytes_written = 0u64;
    let mut had_unrepresentable = false;

    let bom = enc.bom_bytes();
    if !bom.is_empty() {
        writer.write_all(bom)?;
        bytes_written += bom.len() as u64;
    }

    let mut eol_scratch = String::new();
    let mut out_buf = vec![0u8; 64 * 1024];
    let mut rs_encoder = match enc {
        EncodingId::Utf8
        | EncodingId::Utf8Bom
        | EncodingId::Utf16Le
        | EncodingId::Utf16LeBom
        | EncodingId::Utf16Be
        | EncodingId::Utf16BeBom
        | EncodingId::Utf32Le
        | EncodingId::Utf32Be
        | EncodingId::Iso8859_1 => None,
        other => Some(
            other
                .to_encoding_rs()
                .unwrap_or(encoding_rs::UTF_8)
                .new_encoder(),
        ),
    };

    let mut chunks = rope.chunks().peekable();
    while let Some(raw_chunk) = chunks.next() {
        let is_last = chunks.peek().is_none();
        let text_piece: &str = match eol {
            LineEnding::Lf => raw_chunk,
            LineEnding::Crlf => {
                if raw_chunk.as_bytes().contains(&b'\n') {
                    eol_scratch.clear();
                    eol_scratch.reserve(raw_chunk.len() + 64);
                    for ch in raw_chunk.chars() {
                        if ch == '\n' {
                            eol_scratch.push_str("\r\n");
                        } else {
                            eol_scratch.push(ch);
                        }
                    }
                    &eol_scratch
                } else {
                    raw_chunk
                }
            }
            LineEnding::Cr => {
                if raw_chunk.as_bytes().contains(&b'\n') {
                    eol_scratch.clear();
                    eol_scratch.reserve(raw_chunk.len());
                    for ch in raw_chunk.chars() {
                        eol_scratch.push(if ch == '\n' { '\r' } else { ch });
                    }
                    &eol_scratch
                } else {
                    raw_chunk
                }
            }
        };

        encode_and_write_piece(
            text_piece,
            is_last,
            enc,
            &mut rs_encoder,
            &mut out_buf,
            &mut writer,
            &mut bytes_written,
            &mut had_unrepresentable,
        )?;
    }

    // Flush stateful encoder footer (e.g. ISO-2022-JP shift back to ASCII) even if rope was empty
    if rope.len_bytes() == 0 {
        if let Some(ref mut encoder) = rs_encoder {
            let (_, _, written, unrep) = encoder.encode_from_utf8("", &mut out_buf, true);
            if unrep {
                had_unrepresentable = true;
            }
            if written > 0 {
                writer.write_all(&out_buf[..written])?;
                bytes_written += written as u64;
            }
        }
    }

    writer.flush()?;
    let inner = writer.into_inner().map_err(|e| e.into_error())?;
    sync_to_disk(&inner)?;
    Ok((bytes_written, had_unrepresentable))
}

/// Flush `file` to the device. This is where a full disk or a failing network mount can first
/// show up, so errors count as a failed save, except on files that can't be synced at all.
fn sync_to_disk(file: &File) -> io::Result<()> {
    match file.sync_data() {
        Err(e) if !is_sync_unsupported(&e) => Err(e),
        _ => Ok(()),
    }
}

fn is_sync_unsupported(e: &io::Error) -> bool {
    #[cfg(unix)]
    if matches!(
        e.raw_os_error(),
        Some(libc::EINVAL | libc::ENOTSUP | libc::ENOSYS | libc::ENOTTY)
    ) {
        return true;
    }
    e.kind() == io::ErrorKind::Unsupported
}

#[allow(clippy::too_many_arguments)]
fn encode_and_write_piece<W: Write>(
    mut piece: &str,
    is_last: bool,
    enc: EncodingId,
    rs_encoder: &mut Option<encoding_rs::Encoder>,
    out_buf: &mut Vec<u8>,
    writer: &mut W,
    bytes_written: &mut u64,
    had_unrepresentable: &mut bool,
) -> io::Result<()> {
    match enc {
        EncodingId::Utf8 | EncodingId::Utf8Bom => {
            writer.write_all(piece.as_bytes())?;
            *bytes_written += piece.len() as u64;
        }
        EncodingId::Utf16Le
        | EncodingId::Utf16LeBom
        | EncodingId::Utf16Be
        | EncodingId::Utf16BeBom => {
            let le = matches!(enc, EncodingId::Utf16Le | EncodingId::Utf16LeBom);
            out_buf.clear();
            for u in piece.encode_utf16() {
                let b = if le { u.to_le_bytes() } else { u.to_be_bytes() };
                out_buf.extend_from_slice(&b);
                if out_buf.len() >= 60 * 1024 {
                    writer.write_all(out_buf)?;
                    *bytes_written += out_buf.len() as u64;
                    out_buf.clear();
                }
            }
            if !out_buf.is_empty() {
                writer.write_all(out_buf)?;
                *bytes_written += out_buf.len() as u64;
            }
        }
        EncodingId::Utf32Le | EncodingId::Utf32Be => {
            let le = enc == EncodingId::Utf32Le;
            out_buf.clear();
            for c in piece.chars() {
                let b = if le {
                    (c as u32).to_le_bytes()
                } else {
                    (c as u32).to_be_bytes()
                };
                out_buf.extend_from_slice(&b);
                if out_buf.len() >= 60 * 1024 {
                    writer.write_all(out_buf)?;
                    *bytes_written += out_buf.len() as u64;
                    out_buf.clear();
                }
            }
            if !out_buf.is_empty() {
                writer.write_all(out_buf)?;
                *bytes_written += out_buf.len() as u64;
            }
        }
        EncodingId::Iso8859_1 => {
            out_buf.clear();
            for c in piece.chars() {
                let code = c as u32;
                if code <= 0xFF {
                    out_buf.push(code as u8);
                } else {
                    out_buf.push(b'?');
                    *had_unrepresentable = true;
                }
                if out_buf.len() >= 60 * 1024 {
                    writer.write_all(out_buf)?;
                    *bytes_written += out_buf.len() as u64;
                    out_buf.clear();
                }
            }
            if !out_buf.is_empty() {
                writer.write_all(out_buf)?;
                *bytes_written += out_buf.len() as u64;
            }
        }
        _ => {
            let Some(ref mut encoder) = rs_encoder else {
                return Ok(());
            };
            if out_buf.len() < 64 * 1024 {
                out_buf.resize(64 * 1024, 0);
            }
            loop {
                let (res, read, written, had_errors) =
                    encoder.encode_from_utf8(piece, out_buf, is_last);
                if had_errors {
                    *had_unrepresentable = true;
                }
                if written > 0 {
                    writer.write_all(&out_buf[..written])?;
                    *bytes_written += written as u64;
                }
                piece = &piece[read..];
                match res {
                    CoderResult::InputEmpty => break,
                    CoderResult::OutputFull => continue,
                }
            }
        }
    }
    Ok(())
}

/// Spawn a non-blocking background file save worker writing an $O(1)$ `Rope` snapshot to disk.
/// Run `f`, turning a panic into `Err(message)` so a worker thread always reports back instead of
/// leaving the editor waiting forever (e.g. a tab stuck "loading").
pub(crate) fn guard_panic<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|payload| {
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unexpected error".into());
        format!("internal error ({msg})")
    })
}

/// `Some(None)` when `path` doesn't exist, `None` when that can't be told.
pub(crate) fn disk_mtime(path: &Path) -> Option<Option<SystemTime>> {
    match fs::metadata(path).and_then(|m| m.modified()) {
        Ok(t) => Some(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// Read the modification time of each file on a background thread.
pub fn spawn_disk_check(files: Vec<(u64, PathBuf)>, sink: AsyncSink) {
    thread::spawn(move || {
        let mtimes = files
            .into_iter()
            .filter_map(|(id, path)| Some((id, disk_mtime(&path)?)))
            .collect();
        sink(AsyncEvent::DiskMtimes(mtimes));
    });
}

/// Write `job` on a background thread and report the outcome via `sink`.
pub fn spawn_file_save(doc_id: u64, job: SaveJob, sink: AsyncSink) {
    thread::spawn(move || {
        let result =
            guard_panic(|| job.write()).unwrap_or_else(|msg| Err(format!("Save failed: {msg}")));
        sink(AsyncEvent::FileSaved {
            doc_id,
            ticket: job.ticket,
            result,
        });
    });
}

enum SearchWorkerMsg {
    Find(FindSearchJob),
    Smart(SmartHighlightJob),
}

pub struct FindSearchJob {
    pub generation: u64,
    pub doc_id: u64,
    pub doc_version: u64,
    pub rope: Rope,
    pub query: String,
    pub options: SearchOptions,
    pub scopes: Option<Vec<(usize, usize)>>,
    pub sink: AsyncSink,
}

pub struct SmartHighlightJob {
    pub generation: u64,
    pub doc_id: u64,
    pub doc_version: u64,
    pub rope: Rope,
    pub selection: (usize, usize),
    pub token: String,
    pub whole_word: bool,
    pub sink: AsyncSink,
}

/// Lazily spawned single-thread background search worker with atomic generation cancellation.
/// Zero threads are spawned at cold startup; once active, stale queries abort within `< 1 ms`.
pub struct BackgroundSearchWorker {
    tx: Option<mpsc::Sender<SearchWorkerMsg>>,
    latest_find_gen: Arc<AtomicU64>,
    latest_smart_gen: Arc<AtomicU64>,
}

impl Default for BackgroundSearchWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundSearchWorker {
    pub fn new() -> Self {
        Self {
            tx: None,
            latest_find_gen: Arc::new(AtomicU64::new(0)),
            latest_smart_gen: Arc::new(AtomicU64::new(0)),
        }
    }

    fn ensure_started(&mut self) -> &mpsc::Sender<SearchWorkerMsg> {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<SearchWorkerMsg>();
            let find_gen = self.latest_find_gen.clone();
            let smart_gen = self.latest_smart_gen.clone();

            let _ = thread::Builder::new()
                .name("subnotepad-search".into())
                .spawn(move || {
                    while let Ok(first_msg) = rx.recv() {
                        // Drain channel keeping only the latest Find job and latest SmartHighlight job
                        let mut pending_find: Option<FindSearchJob> = None;
                        let mut pending_smart: Option<SmartHighlightJob> = None;
                        match first_msg {
                            SearchWorkerMsg::Find(j) => pending_find = Some(j),
                            SearchWorkerMsg::Smart(j) => pending_smart = Some(j),
                        }
                        while let Ok(next_msg) = rx.try_recv() {
                            match next_msg {
                                SearchWorkerMsg::Find(j) => pending_find = Some(j),
                                SearchWorkerMsg::Smart(j) => pending_smart = Some(j),
                            }
                        }

                        if let Some(job) = pending_find {
                            let my_gen = job.generation;
                            if find_gen.load(Ordering::Relaxed) == my_gen {
                                let res = guard_panic(|| {
                                    search::find_all_in_rope_cancellable(
                                        &job.rope,
                                        &job.query,
                                        &job.options,
                                        job.scopes.as_deref(),
                                        MAX_FIND_MATCHES,
                                        &|| find_gen.load(Ordering::Relaxed) != my_gen,
                                    )
                                })
                                .unwrap_or_else(|msg| {
                                    Err(CancellableSearchError::Regex(format!(
                                        "Search failed: {msg}"
                                    )))
                                });
                                match res {
                                    Ok(matches) => {
                                        if find_gen.load(Ordering::Relaxed) == my_gen {
                                            (job.sink)(AsyncEvent::SearchCompleted {
                                                generation: my_gen,
                                                doc_id: job.doc_id,
                                                doc_version: job.doc_version,
                                                result: Ok(matches),
                                            });
                                        }
                                    }
                                    Err(CancellableSearchError::Regex(e)) => {
                                        if find_gen.load(Ordering::Relaxed) == my_gen {
                                            (job.sink)(AsyncEvent::SearchCompleted {
                                                generation: my_gen,
                                                doc_id: job.doc_id,
                                                doc_version: job.doc_version,
                                                result: Err(e),
                                            });
                                        }
                                    }
                                    Err(CancellableSearchError::Cancelled) => {}
                                }
                            }
                        }

                        if let Some(job) = pending_smart {
                            let my_gen = job.generation;
                            if smart_gen.load(Ordering::Relaxed) == my_gen {
                                let opts = SearchOptions {
                                    case_sensitive: true,
                                    whole_word: job.whole_word,
                                    regex: false,
                                    wrap_around: true,
                                    in_selection: false,
                                    preserve_case: false,
                                };
                                let res = guard_panic(|| {
                                    search::find_all_in_rope_cancellable(
                                        &job.rope,
                                        &job.token,
                                        &opts,
                                        None,
                                        2000,
                                        &|| smart_gen.load(Ordering::Relaxed) != my_gen,
                                    )
                                })
                                .unwrap_or(Err(CancellableSearchError::Cancelled));
                                if let Ok(matches) = res {
                                    if smart_gen.load(Ordering::Relaxed) == my_gen {
                                        (job.sink)(AsyncEvent::SmartHighlightsCompleted {
                                            generation: my_gen,
                                            doc_id: job.doc_id,
                                            doc_version: job.doc_version,
                                            selection: job.selection,
                                            matches,
                                        });
                                    }
                                }
                            }
                        }
                    }
                });

            self.tx = Some(tx);
        }
        self.tx.as_ref().unwrap()
    }

    pub fn cancel_find(&self) -> u64 {
        self.latest_find_gen.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn submit_find(&mut self, mut job: FindSearchJob) -> u64 {
        let next_gen = self.latest_find_gen.fetch_add(1, Ordering::Relaxed) + 1;
        job.generation = next_gen;
        let _ = self.ensure_started().send(SearchWorkerMsg::Find(job));
        next_gen
    }

    pub fn cancel_smart(&self) -> u64 {
        self.latest_smart_gen.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn submit_smart(&mut self, mut job: SmartHighlightJob) -> u64 {
        let next_gen = self.latest_smart_gen.fetch_add(1, Ordering::Relaxed) + 1;
        job.generation = next_gen;
        let _ = self.ensure_started().send(SearchWorkerMsg::Smart(job));
        next_gen
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::encode_str;

    /// Saving over a file keeps its extended attributes (Finder tags etc.) and its ACL.
    #[cfg(target_os = "macos")]
    #[test]
    fn test_save_keeps_macos_xattrs_and_acl() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::process::Command;

        let path = tmp("xattr_acl.txt");
        fs::write(&path, "old").unwrap();
        let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
        let name = CString::new("com.subnotepad.test").unwrap();
        let value = b"tag-value";
        // SAFETY: valid NUL-terminated strings and a live buffer
        let rc = unsafe {
            libc::setxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
                0,
            )
        };
        assert_eq!(rc, 0);
        let acl_ok = Command::new("/bin/chmod")
            .args(["+a", "everyone allow read"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        assert!(acl_ok, "could not add a test ACL");
        let old_ino = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());

        save_rope_streaming(
            &Rope::from_str("new"),
            &path,
            EncodingId::Utf8,
            LineEnding::Lf,
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        // A new inode means the temp file + rename path ran (an in-place fallback would keep
        // the attributes trivially and prove nothing)
        let new_ino = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());
        assert_ne!(old_ino, new_ino, "save fell back to writing in place");

        let mut buf = [0u8; 64];
        // SAFETY: as above, `buf` has room for `buf.len()` bytes
        let got = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                0,
            )
        };
        assert_eq!(got, value.len() as isize);
        assert_eq!(&buf[..value.len()], value);
        let listing = Command::new("/bin/ls")
            .arg("-le")
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&listing.stdout).contains("everyone allow read"),
            "ACL lost: {}",
            String::from_utf8_lossy(&listing.stdout)
        );
        let _ = Command::new("/bin/chmod").arg("-N").arg(&path).status();
        let _ = fs::remove_file(&path);
    }

    /// A file that may be written but not replaced (ACL denies delete) is saved in place.
    #[cfg(target_os = "macos")]
    #[test]
    fn test_save_falls_back_in_place_when_rename_is_denied() {
        use std::process::Command;

        let path = tmp("deny_delete.txt");
        fs::write(&path, "old").unwrap();
        let acl_ok = Command::new("/bin/chmod")
            .args(["+a", "everyone deny delete"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        assert!(acl_ok, "could not add a test ACL");

        let res = save_rope_streaming(
            &Rope::from_str("new"),
            &path,
            EncodingId::Utf8,
            LineEnding::Lf,
        );
        let content = fs::read_to_string(&path);
        let _ = Command::new("/bin/chmod").arg("-N").arg(&path).status();
        let _ = fs::remove_file(&path);
        res.unwrap();
        assert_eq!(content.unwrap(), "new");
    }

    fn tmp(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("subnotepad_async_{}_{}", std::process::id(), name));
        p
    }

    #[test]
    fn test_eol_normalizer_handles_crlf_split_across_chunks() {
        let mut n = StreamingEolNormalizer::new();
        n.feed("a\r\nb\r");
        n.feed("\nc\rd\r");
        n.feed("e");
        let (rope, eol, mixed) = n.finish(LineEnding::Lf);
        assert!(mixed);
        assert_eq!(rope.to_string(), "a\nb\nc\nd\ne");
        assert_eq!(eol, LineEnding::Crlf);
    }

    #[test]
    fn test_streaming_save_matches_encode_str_for_all_eols_and_encodings() {
        let text = "Zażółć gęślą jaźń\nDruga linia\n\nTrzecia";
        let rope = Rope::from_str(text);
        for (enc, eol) in [
            (EncodingId::Windows1250, LineEnding::Crlf),
            (EncodingId::Utf8Bom, LineEnding::Lf),
            (EncodingId::Utf16LeBom, LineEnding::Crlf),
            (EncodingId::Utf16Be, LineEnding::Cr),
            (EncodingId::Utf32Le, LineEnding::Lf),
        ] {
            let path = tmp(&format!("save_{enc:?}.txt"));
            let meta = save_rope_streaming(&rope, &path, enc, eol).unwrap();
            let (expected, _) = encode_str(&LineEnding::apply(text, eol), enc);
            assert_eq!(fs::read(&path).unwrap(), expected, "{enc:?} {eol:?}");
            assert_eq!(meta.bytes_written as usize, expected.len());
            let _ = fs::remove_file(&path);
        }
    }

    #[test]
    fn test_streaming_load_multi_chunk_crlf_and_legacy_encoding_fallback() {
        // > 2 chunks of pure ASCII CRLF, then Windows-1250 bytes only after the first chunk
        let mut text = String::new();
        while text.len() < STREAM_CHUNK_BYTES * 2 + 1234 {
            text.push_str("plain ascii line of text here\r\n");
        }
        text.push_str("Zażółć gęślą jaźń\r\n");
        let (bytes, _) = encode_str(&text, EncodingId::Windows1250);
        let path = tmp("legacy_load.txt");
        fs::write(&path, &bytes).unwrap();

        let cancel = AtomicBool::new(false);
        let p = load_file_streaming(
            &path,
            None,
            EncodingId::Windows1252,
            LineEnding::Lf,
            20,
            false,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(p.line_ending, LineEnding::Crlf);
        assert!(!p.had_decode_errors);
        assert_ne!(p.encoding, EncodingId::Utf8);
        assert!(!p.buffer.to_string_full().contains('\r'));
        assert_eq!(p.disk_size_bytes as usize, bytes.len());

        // Cancellation aborts the load
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            load_file_streaming(
                &path,
                None,
                EncodingId::Windows1252,
                LineEnding::Lf,
                20,
                false,
                &cancel,
                |_, _| {}
            ),
            Err(LoadFailure::Cancelled)
        ));
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_streaming_load_utf8_and_bom_roundtrip() {
        let text = "héllo 日本語\nsecond line\n".repeat(40_000);
        let (bytes, _) = encode_str(&text, EncodingId::Utf8Bom);
        let path = tmp("utf8bom_load.txt");
        fs::write(&path, &bytes).unwrap();
        let cancel = AtomicBool::new(false);
        let p = load_file_streaming(
            &path,
            None,
            EncodingId::Windows1252,
            LineEnding::Lf,
            20,
            false,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(p.encoding, EncodingId::Utf8Bom);
        assert_eq!(p.buffer.to_string_full(), text);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn test_rope_search_matches_buffer_search_and_cancels() {
        let text = "foo bar\nbaz foo\nfoo\n".repeat(50_000);
        let buf = TextBuffer::from_str(&text);
        for (q, opts) in [
            ("foo", SearchOptions::default()),
            (
                "ba[rz]",
                SearchOptions {
                    regex: true,
                    ..Default::default()
                },
            ),
            (
                r"foo\s+bar",
                SearchOptions {
                    regex: true,
                    ..Default::default()
                },
            ),
            ("foo\nfoo", SearchOptions::default()),
        ] {
            let expected = search::find_all(&buf, q, &opts, None).unwrap();
            let got = search::find_all_in_rope_cancellable(
                buf.rope(),
                q,
                &opts,
                None,
                MAX_FIND_MATCHES,
                &|| false,
            )
            .unwrap();
            assert_eq!(got, expected, "query {q:?}");
        }
        let res = search::find_all_in_rope_cancellable(
            buf.rope(),
            "foo",
            &SearchOptions::default(),
            None,
            MAX_FIND_MATCHES,
            &|| true,
        );
        assert_eq!(res, Err(CancellableSearchError::Cancelled));
    }

    /// Streaming decode must give exactly what decoding the whole file at once gives, wherever
    /// chunk boundaries fall: inside multi-byte sequences, between `\r` and `\n`, or in a BOM.
    #[test]
    fn streaming_decode_matches_one_shot_decode_at_any_chunk_size() {
        use crate::encoding::{decode_bytes, encode_str};
        use crate::test_support::Rng;

        let encodings = [
            EncodingId::Utf8,
            EncodingId::Utf8Bom,
            EncodingId::Utf16Le,
            EncodingId::Utf16LeBom,
            EncodingId::Utf16Be,
            EncodingId::Utf16BeBom,
            EncodingId::Utf32Le,
            EncodingId::Utf32Be,
            EncodingId::Iso8859_1,
            EncodingId::Windows1252,
            EncodingId::ShiftJis,
            EncodingId::EucJp,
            EncodingId::Gb18030,
            EncodingId::Big5,
            EncodingId::EucKr,
        ];
        let pool = [
            'a', 'Z', ' ', '\t', '\r', '\n', '\r', '\n', 'é', 'ß', '日', '本', '語', '😀',
        ];
        let path =
            std::env::temp_dir().join(format!("subnotepad_stream_fuzz_{}.bin", std::process::id()));
        for seed in 0..1500u64 {
            let mut rng = Rng::new(seed);
            let enc = *rng.pick(&encodings);
            let len = rng.below(200);
            let text: String = (0..len).map(|_| *rng.pick(&pool)).collect();
            let (mut bytes, _) = encode_str(&text, enc);
            // Sometimes break the encoding with stray bytes
            for _ in 0..rng.below(3) {
                let at = rng.below(bytes.len() + 1);
                bytes.insert(at, rng.below(256) as u8);
            }
            fs::write(&path, &bytes).unwrap();
            let chunk = 1 + rng.below(17);

            let got = load_file_streaming_chunked(
                &path,
                Some(enc),
                EncodingId::Windows1252,
                LineEnding::Lf,
                0,
                false,
                chunk,
                &AtomicBool::new(false),
                |_, _| {},
            )
            .unwrap();
            let (decoded, had_errors) = decode_bytes(&bytes, enc);
            let (expected, eol) = LineEnding::detect_and_normalize(&decoded, LineEnding::Lf);
            let ctx = format!("seed {seed}, {enc:?}, chunk {chunk}, bytes {bytes:?}");
            assert_eq!(got.buffer.to_string_full(), expected, "{ctx}");
            assert_eq!(got.line_ending, eol, "{ctx}");
            assert_eq!(got.had_decode_errors, had_errors, "{ctx}");
        }
        let _ = fs::remove_file(&path);
    }
}
