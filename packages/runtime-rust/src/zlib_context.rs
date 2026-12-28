// The native side of Node's zlib streams, after `ZlibContext` in
// src/node_zlib.cc of Node 24. A handle keeps one codec open over any number
// of writes; the one-shot functions run a whole input through it.

const ZLIB_DEFLATE: u8 = 1;
const ZLIB_INFLATE: u8 = 2;
const ZLIB_GZIP: u8 = 3;
const ZLIB_GUNZIP: u8 = 4;
const ZLIB_DEFLATE_RAW: u8 = 5;
const ZLIB_INFLATE_RAW: u8 = 6;
const ZLIB_UNZIP: u8 = 7;
const ZLIB_FINISH: i32 = 4;

/// The parameters of `new Zlib(mode)` and `init` of the native binding.
#[derive(Clone)]
pub struct ZlibSettings {
    pub mode: u8,
    /// 0 takes the window size from the header of the compressed stream.
    pub window_bits: i32,
    pub level: i32,
    pub mem_level: i32,
    pub strategy: i32,
    pub dictionary: Option<JsBytes<u8>>,
}

impl ZlibSettings {
    pub fn new(mode: u8) -> Self {
        Self {
            mode,
            window_bits: 15,
            level: -1,
            mem_level: 8,
            strategy: 0,
            dictionary: None,
        }
    }

    fn compresses(&self) -> bool {
        matches!(self.mode, ZLIB_DEFLATE | ZLIB_GZIP | ZLIB_DEFLATE_RAW)
    }

    fn raw(&self) -> bool {
        matches!(self.mode, ZLIB_DEFLATE_RAW | ZLIB_INFLATE_RAW)
    }

    fn open(&self) -> ZlibCodec {
        let window = match self.mode {
            // A window of 256 bytes exists only behind the zlib header.
            ZLIB_GZIP => self.window_bits.max(9) + 16,
            ZLIB_DEFLATE_RAW => -self.window_bits.max(9),
            ZLIB_GUNZIP => self.window_bits + 16,
            ZLIB_UNZIP => self.window_bits + 32,
            _ => self.window_bits,
        };
        let mut codec = if self.compresses() {
            ZlibCodec::Deflate(zlib_rs::Deflate::with_config(zlib_rs::DeflateConfig {
                level: self.level,
                method: zlib_rs::Method::Deflated,
                window_bits: window,
                mem_level: self.mem_level,
                strategy: zlib_strategy(self.strategy),
            }))
        } else {
            ZlibCodec::Inflate(zlib_rs::Inflate::new(!self.raw(), window as u8))
        };
        // Gzip takes no dictionary, and the decoders with a header ask for
        // theirs when the stream needs it.
        if let Some(dictionary) = self.dictionary.as_ref().map(bytes_u8_values) {
            let set = match &mut codec {
                ZlibCodec::Deflate(stream) => {
                    self.mode == ZLIB_GZIP || stream.set_dictionary(&dictionary).is_ok()
                }
                ZlibCodec::Inflate(stream) => {
                    !self.raw() || stream.set_dictionary(&dictionary).is_ok()
                }
            };
            if !set {
                throw_error_code("Failed to set dictionary".to_owned(), "Z_STREAM_ERROR");
            }
        }
        codec
    }
}

fn zlib_strategy(strategy: i32) -> zlib_rs::Strategy {
    zlib_rs::Strategy::try_from(strategy)
        .unwrap_or_else(|()| zlib_setting_invalid("strategy", strategy))
}

fn zlib_setting_invalid(what: &str, value: i32) -> ! {
    throw_range_error_code(
        format!("The value of \"options.{what}\" is out of range. Received {value}"),
        "ERR_OUT_OF_RANGE",
    )
}

enum ZlibCodec {
    Deflate(zlib_rs::Deflate),
    Inflate(zlib_rs::Inflate),
}

/// The return codes of zlib that a step can end with.
#[derive(Clone, Copy, PartialEq)]
enum ZlibStatus {
    Ok,
    End,
    Buffer,
    NeedDictionary,
    Data,
    Stream,
    Memory,
}

/// What `onerror` of a handle receives, and what a one-shot function throws.
pub struct ZlibFailure {
    pub message: String,
    pub errno: f64,
    pub code: &'static str,
}

pub struct ZlibHandleData {
    mode: u8,
    settings: Option<ZlibSettings>,
    codec: Option<ZlibCodec>,
    /// Another gzip member can follow the one that ended.
    members: bool,
    /// How many bytes of the gzip magic an Unzip stream has seen, until it
    /// knows what it reads.
    magic: Option<u8>,
}

impl Trace for ZlibHandleData {
    fn trace(&self, tracer: &mut Tracer<'_>) {
        if let Some(dictionary) = self.settings.as_ref().and_then(|own| own.dictionary.as_ref()) {
            tracer.edge(dictionary);
        }
    }
}

impl ClearEdges for ZlibHandleData {
    fn clear_edges(&mut self) {
        self.settings = None;
        self.codec = None;
    }
}

pub type JsZlibHandle = Gc<ZlibHandleData>;

pub fn zlib_handle_new(mode: f64) -> JsZlibHandle {
    if !(1.0..=11.0).contains(&mode) || mode.fract() != 0.0 {
        throw_type_error("Bad argument".to_owned());
    }
    if mode > f64::from(ZLIB_UNZIP) {
        throw_error_code(
            "js-rust: brotli and zstd handles are not ported".to_owned(),
            "JSR1031",
        );
    }
    Gc::new(ZlibHandleData::new(mode as u8))
}

pub fn zlib_handle_init(handle: &JsZlibHandle, settings: ZlibSettings) {
    handle.with_mut(|data| {
        let mode = data.mode;
        data.init(ZlibSettings { mode, ..settings });
    });
}

pub fn zlib_handle_reset(handle: &JsZlibHandle) {
    handle.with_mut(ZlibHandleData::reset);
}

/// `deflateParams`. Node changes nothing for gzip, and the decoders have
/// nothing to change.
pub fn zlib_handle_params(handle: &JsZlibHandle, level: f64, strategy: f64) -> Result<(), ZlibFailure> {
    handle.with_mut(|data| {
        let Some(ZlibCodec::Deflate(stream)) = data.codec.as_mut() else {
            return Ok(());
        };
        if data.mode == ZLIB_GZIP {
            return Ok(());
        }
        stream
            .set_params(level as i32, zlib_strategy(strategy as i32))
            .map(|_| ())
            .map_err(|_| ZlibFailure {
                message: "Failed to set parameters".to_owned(),
                errno: -2.0,
                code: "Z_STREAM_ERROR",
            })
    })
}

pub fn zlib_handle_close(handle: &JsZlibHandle) {
    handle.with_mut(|data| data.codec = None);
}

/// One step: consume up to `in_len` bytes of `input` at `in_off` and write up
/// to `out_len` bytes into `output` at `out_off` with the given flush flag.
/// Returns the output and input space that remains.
#[allow(clippy::too_many_arguments)]
pub fn zlib_handle_write_sync(
    handle: &JsZlibHandle,
    flush: f64,
    input: &JsBytes<u8>,
    in_off: f64,
    in_len: f64,
    output: &JsBytes<u8>,
    out_off: f64,
    out_len: f64,
) -> Result<(f64, f64), ZlibFailure> {
    let whole = |value: f64| value.max(0.0) as usize;
    let (in_off, in_len) = (whole(in_off), whole(in_len));
    let (out_off, out_len) = (whole(out_off), whole(out_len));
    if (in_off + in_len) as f64 > bytes_len(input)
        || (out_off + out_len) as f64 > bytes_len(output)
    {
        throw_range_error("zlib handle write is out of bounds".to_owned());
    }
    // The input and the output can be views of the same memory.
    let mut produced = vec![0u8; out_len];
    let (consumed, written) = zlib_with_input(input, |source| {
        let chunk = &source[in_off..in_off + in_len];
        handle.with_mut(|data| data.step(flush as i32, chunk, &mut produced))
    })?;
    bytes_update(output, out_off, written, |target| {
        target.copy_from_slice(&produced[..written])
    });
    Ok(((out_len - written) as f64, (in_len - consumed) as f64))
}

/// Runs a whole input, as `processChunkSync` does.
pub fn zlib_process(
    settings: ZlibSettings,
    input: &JsBytes<u8>,
    finish_flush: i32,
    max_output: f64,
) -> Result<JsBytes<u8>, ZlibFailure> {
    zlib_with_input(input, |source| {
        zlib_process_bytes(settings, source, finish_flush, max_output)
    })
    .map(zlib_buffer)
}

fn zlib_process_bytes(
    settings: ZlibSettings,
    source: &[u8],
    finish_flush: i32,
    max_output: f64,
) -> Result<Vec<u8>, ZlibFailure> {
    let mut data = ZlibHandleData::new(settings.mode);
    data.init(settings);
    let mut output = Vec::new();
    let mut offset = 0;
    // The room grows with the output, so that a large one takes few steps.
    let mut room = 16 * 1024;
    loop {
        let start = output.len();
        output.resize(start + room, 0);
        let (consumed, written) =
            data.step(finish_flush, &source[offset..], &mut output[start..])?;
        offset += consumed;
        output.truncate(start + written);
        if output.len() as f64 > max_output {
            throw_range_error_code(
                format!(
                    "Cannot create a Buffer larger than {} bytes",
                    format_number(max_output)
                ),
                "ERR_BUFFER_TOO_LARGE",
            );
        }
        if written < room {
            return Ok(output);
        }
        room = (room * 2).min(1 << 20);
    }
}

/// A whole input through a decoder with Node's default options.
fn zlib_decode(mode: u8, input: &JsBytes<u8>) -> JsBytes<u8> {
    zlib_process(ZlibSettings::new(mode), input, ZLIB_FINISH, f64::INFINITY)
        .unwrap_or_else(|failure| throw_error_code(failure.message, failure.code))
}

impl ZlibHandleData {
    fn new(mode: u8) -> Self {
        Self {
            mode,
            settings: None,
            codec: None,
            members: mode == ZLIB_GUNZIP,
            magic: (mode == ZLIB_UNZIP).then_some(0),
        }
    }

    fn init(&mut self, settings: ZlibSettings) {
        let check = |what: &str, value: i32, valid: std::ops::RangeInclusive<i32>| {
            if !valid.contains(&value) {
                zlib_setting_invalid(what, value);
            }
        };
        if settings.window_bits != 0 || settings.compresses() || settings.raw() {
            check("windowBits", settings.window_bits, 8..=15);
        }
        check("level", settings.level, -1..=9);
        check("memLevel", settings.mem_level, 1..=9);
        self.codec = Some(settings.open());
        self.settings = Some(settings);
    }

    fn reset(&mut self) {
        if self.codec.is_some() {
            self.codec = self.settings.as_ref().map(ZlibSettings::open);
        }
    }

    /// Unzip reads gzip when its input starts with the magic of gzip.
    fn detect(&mut self, input: &[u8]) {
        for byte in input {
            match self.magic {
                Some(0) if *byte == 0x1f => self.magic = Some(1),
                Some(seen) => {
                    self.members = seen == 1 && *byte == 0x8b;
                    self.magic = None;
                }
                None => return,
            }
        }
    }

    /// The input consumed and the output written by one call of the codec.
    fn step(
        &mut self,
        flush: i32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(usize, usize), ZlibFailure> {
        if self.codec.is_none() {
            throw_error("zlib binding closed".to_owned());
        }
        self.detect(input);
        let mut done = (0, 0);
        let mut status = self.advance(flush, input, output, &mut done);
        let mut missing = "Missing dictionary";
        if status == ZlibStatus::NeedDictionary
            && let Some(dictionary) = self.settings.as_ref().and_then(|own| own.dictionary.as_ref())
            && let Some(ZlibCodec::Inflate(stream)) = self.codec.as_mut()
        {
            if stream.set_dictionary(&bytes_u8_values(dictionary)).is_ok() {
                status = self.advance(flush, input, output, &mut done);
            } else {
                missing = "Bad dictionary";
            }
        }
        // More bytes after a gzip member are another member, or garbage;
        // zero bytes are padding.
        while self.members
            && status == ZlibStatus::End
            && input.get(done.0).is_some_and(|byte| *byte != 0)
        {
            self.reset();
            status = self.advance(flush, input, output, &mut done);
        }
        let (fallback, errno, code) = match status {
            ZlibStatus::Ok | ZlibStatus::Buffer
                if flush == ZLIB_FINISH && done.1 < output.len() =>
            {
                ("unexpected end of file", -5.0, ZLIB_BUF_ERROR)
            }
            ZlibStatus::Ok | ZlibStatus::Buffer | ZlibStatus::End => return Ok(done),
            ZlibStatus::NeedDictionary => (missing, 2.0, "Z_NEED_DICT"),
            ZlibStatus::Stream => ("Zlib error", -2.0, "Z_STREAM_ERROR"),
            ZlibStatus::Data => ("Zlib error", -3.0, ZLIB_DATA_ERROR),
            ZlibStatus::Memory => ("Zlib error", -4.0, "Z_MEM_ERROR"),
        };
        let message = match self.codec.as_ref() {
            Some(ZlibCodec::Deflate(stream)) => stream.error_message(),
            Some(ZlibCodec::Inflate(stream)) => stream.error_message(),
            None => None,
        };
        Err(ZlibFailure {
            message: message.unwrap_or(fallback).to_owned(),
            errno,
            code,
        })
    }

    /// Calls the codec with what is left of the input and of the output.
    fn advance(
        &mut self,
        flush: i32,
        input: &[u8],
        output: &mut [u8],
        done: &mut (usize, usize),
    ) -> ZlibStatus {
        let (input, output) = (&input[done.0..], &mut output[done.1..]);
        let status = |status: zlib_rs::Status| match status {
            zlib_rs::Status::Ok => ZlibStatus::Ok,
            zlib_rs::Status::BufError => ZlibStatus::Buffer,
            zlib_rs::Status::StreamEnd => ZlibStatus::End,
        };
        let (result, read, wrote) = match self.codec.as_mut().expect("an open codec") {
            ZlibCodec::Deflate(stream) => {
                let flush = zlib_rs::DeflateFlush::try_from(flush).unwrap_or_default();
                let before = (stream.total_in(), stream.total_out());
                let result = match stream.compress(input, output, flush) {
                    Ok(done) => status(done),
                    Err(zlib_rs::DeflateError::MemError) => ZlibStatus::Memory,
                    Err(zlib_rs::DeflateError::DataError) => ZlibStatus::Data,
                    Err(zlib_rs::DeflateError::StreamError) => ZlibStatus::Stream,
                };
                (result, stream.total_in() - before.0, stream.total_out() - before.1)
            }
            ZlibCodec::Inflate(stream) => {
                let flush = zlib_rs::InflateFlush::try_from(flush)
                    .unwrap_or(zlib_rs::InflateFlush::SyncFlush);
                let before = (stream.total_in(), stream.total_out());
                let result = match stream.decompress(input, output, flush) {
                    Ok(done) => status(done),
                    Err(zlib_rs::InflateError::NeedDict { .. }) => ZlibStatus::NeedDictionary,
                    Err(zlib_rs::InflateError::MemError) => ZlibStatus::Memory,
                    Err(zlib_rs::InflateError::DataError) => ZlibStatus::Data,
                    Err(zlib_rs::InflateError::StreamError) => ZlibStatus::Stream,
                };
                (result, stream.total_in() - before.0, stream.total_out() - before.1)
            }
        };
        done.0 += read as usize;
        done.1 += wrote as usize;
        result
    }
}
