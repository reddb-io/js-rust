use super::*;

pub(super) fn apis() -> Vec<Api> {
    let mut entries = vec![
        Api::native(
            "zlib",
            "gzipSync",
            Lowering::Zlib,
            vec![call!(
                "zlib.gzipSync",
                [Type::bytes()],
                Type::bytes(),
                "zlib_gzip_sync"
            )],
            "Every input and option of Node except info; levels other than the default can compress to other bytes than Node",
            &["tests/corpus/rust-native-zlib/gzip.ts"],
        ),
        Api::native(
            "zlib",
            "gunzipSync",
            Lowering::Zlib,
            vec![call!(
                "zlib.gunzipSync",
                [Type::bytes()],
                Type::bytes(),
                "zlib_gunzip_sync"
            )],
            "Every input and option of Node except info; levels other than the default can compress to other bytes than Node",
            &["tests/corpus/rust-native-zlib/gzip.ts"],
        ),
        Api::native(
            "zlib",
            "inflateSync",
            Lowering::Zlib,
            vec![call!(
                "zlib.inflateSync",
                [Type::bytes()],
                Type::bytes(),
                "zlib_inflate_sync"
            )],
            "Every input and option of Node except info; levels other than the default can compress to other bytes than Node",
            &["tests/corpus/rust-native-zlib/values.ts"],
        ),
        Api::native(
            "zlib",
            "deflateSync",
            Lowering::Zlib,
            vec![
                call!(
                    "zlib.deflateSync",
                    [Type::bytes()],
                    Type::bytes(),
                    "zlib_deflate_sync"
                ),
                call!(
                    "zlib.deflateSyncLevel",
                    [Type::bytes(), Type::F64],
                    Type::bytes(),
                    "zlib_deflate_sync_level"
                ),
            ],
            "Every input and option of Node except info; levels other than the default can compress to other bytes than Node",
            &["tests/corpus/rust-native-zlib/values.ts"],
        ),
    ];
    // The streams of zlib itself.
    entries.extend(
        [
            "createDeflate",
            "createDeflateRaw",
            "createGunzip",
            "createGzip",
            "createInflate",
            "createInflateRaw",
            "createUnzip",
        ]
        .map(|member| {
            Api::special(
                "zlib",
                member,
                Access::Call,
                "dyn.moduleConstant",
                "native_node_function_call",
                "A native zlib stream with Node's options, events, flush, params, reset, close and `_handle`; levels other than the default can compress to other bytes than Node",
                &[
                    "tests/corpus/rust-native-zlib-streams/main.cjs",
                    "tests/corpus/rust-native-zlib-handle/main.cjs",
                ],
            )
        }),
    );
    // The brotli and zstd codecs are not ported. undici's fetch builds them
    // only when a response is compressed, so the module loads and the
    // constructor throws JSR1031 when reached.
    entries.extend(
        [
            (
                "createBrotliCompress",
                "zlib.createBrotliCompressRefused",
                "native_zlib_brotli_compress_refused",
            ),
            (
                "createBrotliDecompress",
                "zlib.createBrotliDecompressRefused",
                "native_zlib_brotli_decompress_refused",
            ),
            (
                "createZstdCompress",
                "zlib.createZstdCompressRefused",
                "native_zlib_zstd_compress_refused",
            ),
            (
                "createZstdDecompress",
                "zlib.createZstdDecompressRefused",
                "native_zlib_zstd_decompress_refused",
            ),
        ]
        .into_iter()
        .map(|(member, ir, helper)| {
            Api::native(
                "zlib",
                member,
                Lowering::Direct,
                vec![Builtin {
                    ir,
                    args: vec![Type::Dyn],
                    result: Type::Dyn,
                    implementation: Implementation::NativeHelper(helper),
                }],
                "Explicit refusal: brotli and zstd streams throw JSR1031",
                &["tests/corpus/rust-native-zlib-stream-refusals/main.cjs"],
            )
        }),
    );
    entries
}
