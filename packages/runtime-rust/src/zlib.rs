use flate2::{Compress, Compression, Crc, FlushCompress, Status};

/// Node's zlib error codes: a corrupt stream is Z_DATA_ERROR, one that ends
/// before its stream does is Z_BUF_ERROR (`err.code` on the thrown Error).
const ZLIB_DATA_ERROR: &str = "Z_DATA_ERROR";
const ZLIB_BUF_ERROR: &str = "Z_BUF_ERROR";

/// Compress bytes with Node's default zlib wrapper and compression level.
pub fn zlib_deflate_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    let output = zlib_with_input(input, |source| zlib_compress_bytes(source, true));
    zlib_buffer(output)
}

/// A frontend-validated integer compression level.
pub fn zlib_deflate_sync_level(input: &JsBytes<u8>, level: f64) -> JsBytes<u8> {
    assert!(
        (-1.0..=9.0).contains(&level) && level.fract() == 0.0,
        "js-rust: invalid native deflate level"
    );
    let compression = if level == -1.0 {
        Compression::default()
    } else {
        Compression::new(level as u32)
    };
    let output = zlib_with_input(input, |source| {
        zlib_compress_bytes_level(source, true, compression)
    });
    zlib_buffer(output)
}

/// deflateRawSync: the same DEFLATE stream with no zlib wrapper.
pub fn zlib_deflate_raw_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    let output = zlib_with_input(input, |source| zlib_compress_bytes(source, false));
    zlib_buffer(output)
}

/// Inflate bytes carrying a zlib wrapper. Invalid input throws a catchable
/// JavaScript Error using Node's observable messages for the supported
/// header-corruption and truncated-stream cases.
pub fn zlib_inflate_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    zlib_decode(ZLIB_INFLATE, input)
}

// The zlib APIs return Node Buffers, not plain Uint8Array values.
fn zlib_buffer(output: Vec<u8>) -> JsBytes<u8> {
    let bytes = bytes_from_elements(output);
    bytes.with_mut(|data| data.buffer = true);
    bytes
}

/// inflateRawSync: a headerless DEFLATE stream (deflateRawSync's output).
pub fn zlib_inflate_raw_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    zlib_decode(ZLIB_INFLATE_RAW, input)
}

/// gzipSync: raw DEFLATE inside Node's gzip framing — the 10-byte header
/// zlib itself writes at the default level (no name, no extra fields, an
/// unset mtime, platform OS byte), then the CRC32 and the input length.
pub fn zlib_gzip_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    let output = zlib_with_input(input, |source| {
        let os = if cfg!(windows) { 10 } else { 3 };
        let mut output = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, os];
        output.extend_from_slice(&zlib_compress_bytes(source, false));
        let mut crc = Crc::new();
        crc.update(source);
        output.extend_from_slice(&crc.sum().to_le_bytes());
        output.extend_from_slice(&(source.len() as u32).to_le_bytes());
        output
    });
    zlib_buffer(output)
}

/// gunzipSync: every member of a gzip file. Every rejection carries the
/// message and code Node's zlib reports.
pub fn zlib_gunzip_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    zlib_decode(ZLIB_GUNZIP, input)
}

/// unzipSync: Node's auto-detecting decompressor — the gzip magic picks the
/// gzip path, a valid zlib header the zlib path, anything else is the
/// header-check rejection zlib's windowBits+32 mode reports.
pub fn zlib_unzip_sync(input: &JsBytes<u8>) -> JsBytes<u8> {
    zlib_decode(ZLIB_UNZIP, input)
}

/// Node's zlib.crc32(data[, value]). The supplied value is the previous
/// finalized CRC, so resume by complementing it before and after the update.
pub fn zlib_crc32(input: &JsBytes<u8>, value: f64) -> f64 {
    if !value.is_finite() || value.trunc() != value {
        throw_range_error_code(
            format!(
                "The value of \"value\" is out of range. It must be an integer. Received {}",
                format_number(value)
            ),
            "ERR_OUT_OF_RANGE",
        );
    }
    if !(0.0..=4_294_967_295.0).contains(&value) {
        throw_range_error_code(
            format!(
                "The value of \"value\" is out of range. It must be >= 0 && <= 4294967295. Received {}",
                format_number(value)
            ),
            "ERR_OUT_OF_RANGE",
        );
    }
    let mut crc = (value as u32) ^ u32::MAX;
    zlib_with_input(input, |source| {
        for byte in source {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
            }
        }
    });
    (crc ^ u32::MAX) as f64
}

/// Schedule a default-options codec on the next loop turn. Runtime handles,
/// exception slots, and callback execution stay on the owning thread.
type ZlibCodecCallback = Box<dyn FnOnce(Option<JsError>, Option<JsBytes<u8>>)>;

/// Promise projection of the existing error-first raw codec. Scheduling and
/// buffer ownership stay identical to the callback path on the owning thread.
pub fn zlib_raw_promise(input: &JsBytes<u8>, compressing: bool) -> JsPromise<JsBytes<u8>> {
    let promise = promise_new();
    let guard = promise.clone();
    promise_run_segment(&guard, || {
        zlib_raw_promise_start(&promise, input, compressing, -1.0)
    });
    promise
}

/// Called inside a promise segment: option-validation throws become rejections,
/// and successful codecs retain the error-first path's deferred completion.
pub fn zlib_raw_promise_start(
    promise: &JsPromise<JsBytes<u8>>,
    input: &JsBytes<u8>,
    compressing: bool,
    level: f64,
) {
    let compression = zlib_raw_compression_level(level);
    let target = promise.clone();
    zlib_codec_async_level(
        input,
        1,
        compressing,
        compression,
        Box::new(move |error, value| {
            if let Some(error) = error {
                let _ = promise_reject(&target, caught_value(error));
            } else {
                let _ = promise_fulfill(
                    &target,
                    value.expect("js-rust: zlib success without a Buffer"),
                );
            }
        }),
    );
}

fn zlib_raw_compression_level(level: f64) -> Compression {
    if level.is_nan() || level == -1.0 {
        return Compression::default();
    }
    if !level.is_finite() {
        throw_range_error_code(
            format!(
                "The value of \"options.level\" is out of range. It must be a finite number. Received {}",
                format_number(level)
            ),
            "ERR_OUT_OF_RANGE",
        );
    }
    if !(-1.0..=9.0).contains(&level) {
        throw_range_error_code(
            format!(
                "The value of \"options.level\" is out of range. It must be >= -1 and <= 9. Received {}",
                format_number(level)
            ),
            "ERR_OUT_OF_RANGE",
        );
    }
    Compression::new(level as u32)
}

pub fn zlib_codec_async(
    input: &JsBytes<u8>,
    mode: u8,
    compressing: bool,
    callback: ZlibCodecCallback,
) {
    zlib_codec_async_level(input, mode, compressing, Compression::default(), callback);
}

fn zlib_codec_async_level(
    input: &JsBytes<u8>,
    mode: u8,
    compressing: bool,
    level: Compression,
    callback: ZlibCodecCallback,
) {
    let input = input.clone();
    process_next_tick(Box::new(move || {
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match (mode, compressing) {
                (0, true) => zlib_deflate_sync(&input),
                (0, false) => zlib_inflate_sync(&input),
                (1, true) => zlib_buffer(zlib_with_input(&input, |source| {
                    zlib_compress_bytes_level(source, false, level)
                })),
                (1, false) => zlib_inflate_raw_sync(&input),
                (2, true) => zlib_gzip_sync(&input),
                (2, false) => zlib_gunzip_sync(&input),
                (3, false) => zlib_unzip_sync(&input),
                _ => unreachable!("js-rust invariant: invalid zlib codec mode"),
            }));
        match outcome {
            Ok(value) => callback(None, Some(value)),
            Err(payload) => {
                let caught = caught_from_panic(payload);
                callback(Some(caught_error_value(&caught)), None);
            }
        }
    }));
}

/// The shared one-shot deflate loop: Node's default compression level, with
/// or without the zlib wrapper. Compression of valid input cannot fail.
fn zlib_compress_bytes(source: &[u8], zlib_header: bool) -> Vec<u8> {
    zlib_compress_bytes_level(source, zlib_header, Compression::default())
}

fn zlib_compress_bytes_level(source: &[u8], zlib_header: bool, level: Compression) -> Vec<u8> {
    let mut compressor = Compress::new(level, zlib_header);
    let mut output = Vec::new();
    let mut consumed = 0;
    loop {
        output.reserve(32 * 1024);
        let input_before = compressor.total_in();
        let output_before = compressor.total_out();
        let status = compressor
            .compress_vec(&source[consumed..], &mut output, FlushCompress::Finish)
            .expect("js-rust: zlib deflate failed");
        consumed += (compressor.total_in() - input_before) as usize;
        if status == Status::StreamEnd {
            return output;
        }
        assert!(
            compressor.total_in() != input_before || compressor.total_out() != output_before,
            "js-rust: zlib deflate made no progress",
        );
    }
}

/// Compression is synchronous and cannot call JS or mutate the input. Borrow
/// direct storage, including offset views; preserve materialization for views
/// backed by other element types. Callers create the GC result after this scope.
fn zlib_with_input<R>(input: &JsBytes<u8>, body: impl FnOnce(&[u8]) -> R) -> R {
    bytes_with_read_slice(input, |source| match source {
        Some(source) => body(source),
        None => body(&bytes_u8_values(input)),
    })
}

#[cfg(test)]
#[path = "zlib.test.rs"]
mod zlib_input_tests;
