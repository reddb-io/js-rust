use super::*;
pub(super) fn apis() -> Vec<Api> {
    vec![
        Api::native(
            "crypto",
            "sign",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.signOneShot",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_sign_value"),
            }],
            "One-shot sign(algorithm, data, key) for Ed25519 (algorithm null) and RSA-SHA256 PEM private keys returning a Buffer; other key types, digests, encrypted keys and the callback form throw JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "verify",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.verifyOneShot",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_verify_value"),
            }],
            "One-shot verify(algorithm, data, key, signature) for Ed25519 and RSA-SHA256 with PEM private or SPKI public keys; other key types and digests throw JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "randomFillSync",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.randomFillSync",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_random_fill_sync"),
            }],
            "randomFillSync(buffer[, offset[, size]]) over Buffer/Uint8Array views from the OS entropy source, returning the same view",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        // `crypto.getRandomValues(new Uint8Array(n))` (jose's generateCek).
        Api::native(
            "crypto",
            "getRandomValues",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.getRandomValues",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_get_random_values"),
            }],
            "getRandomValues(Uint8Array | Buffer) up to 65536 bytes from the OS entropy source, returning the same view; other typed arrays and larger views throw JSR1031",
            &["tests/corpus/rust-native-crypto-get-random-values/main.mjs"],
        ),
        Api::native(
            "crypto",
            "getCiphers",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.getCiphers",
                args: vec![],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_get_ciphers"),
            }],
            "The pinned Node 24 OpenSSL cipher name list (names only; createCipheriv is not ported)",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "getHashes",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.getHashes",
                args: vec![],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_get_hashes"),
            }],
            "The pinned Node 24 OpenSSL digest name list",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "getCurves",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.getCurves",
                args: vec![],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_get_curves"),
            }],
            "The pinned Node 24 OpenSSL curve name list",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createVerify",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createVerifyRefused",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_verify"),
            }],
            "Explicit refusal: createVerify throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createCipheriv",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createCipherivRefused",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_cipheriv"),
            }],
            "Explicit refusal: createCipheriv throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createDecipheriv",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createDecipherivRefused",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_decipheriv"),
            }],
            "Explicit refusal: createDecipheriv throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createECDH",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createECDHRefused",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_ecdh"),
            }],
            "Explicit refusal: createECDH throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createDiffieHellman",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createDiffieHellmanRefused",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_diffie_hellman"),
            }],
            "Explicit refusal: createDiffieHellman throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createDiffieHellmanGroup",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createDiffieHellmanGroupRefused",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper(
                    "native_crypto_create_diffie_hellman_group",
                ),
            }],
            "Explicit refusal: createDiffieHellmanGroup throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "diffieHellman",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.diffieHellmanRefused",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_diffie_hellman"),
            }],
            "Explicit refusal: diffieHellman throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "generateKeyPairSync",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.generateKeyPairSyncRefused",
                args: vec![Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper(
                    "native_crypto_generate_key_pair_sync",
                ),
            }],
            "Explicit refusal: generateKeyPairSync throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "generateKeyPair",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.generateKeyPairRefused",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_generate_key_pair"),
            }],
            "Explicit refusal: generateKeyPair throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createPublicKey",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createPublicKeyRefused",
                args: vec![Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_public_key"),
            }],
            "Explicit refusal: createPublicKey throws JSR1031",
            &["tests/corpus/rust-native-crypto-load-time/main.cjs"],
        ),
        Api::native(
            "crypto",
            "randomUUID",
            Lowering::Direct,
            vec![call!(
                "crypto.randomUUID",
                [],
                Type::String,
                "crypto_random_uuid"
            )],
            "Zero-argument UUID v4 generation through the Rust OS entropy source; options and function values refused",
            &["tests/corpus/rust-native-platform/crypto.ts"],
        ),
        Api::native(
            "crypto",
            "randomBytes",
            Lowering::Direct,
            vec![call!(
                "crypto.randomBytes",
                [Type::F64],
                Type::bytes(),
                "crypto_random_bytes"
            )],
            "Synchronous randomBytes(size) returning a native Buffer from the OS entropy source with Node's size RangeError; the callback overload remains refused",
            &["tests/corpus/rust-native-crypto-random-bytes/main.ts"],
        ),
        Api::native(
            "crypto",
            "createHash",
            Lowering::Special,
            vec![
                call!(
                    "crypto.hashString",
                    [Type::String, Type::String, Type::String],
                    Type::String,
                    "crypto_hash_digest_string"
                ),
                call!(
                    "crypto.hashBytes",
                    [Type::String, Type::bytes(), Type::String],
                    Type::String,
                    "crypto_hash_digest_bytes"
                ),
                call!(
                    "crypto.hashStrings",
                    [Type::String, strings(), Type::String],
                    Type::String,
                    "crypto_hash_digest_strings"
                ),
                call!(
                    "crypto.hashNew",
                    [Type::String],
                    Type::CryptoHash,
                    "crypto_hash_new"
                ),
                call!(
                    "crypto.hashUpdateString",
                    [Type::CryptoHash, Type::String],
                    Type::CryptoHash,
                    "crypto_hash_update_string"
                ),
                call!(
                    "crypto.hashUpdateBytes",
                    [Type::CryptoHash, Type::bytes()],
                    Type::CryptoHash,
                    "crypto_hash_update_bytes"
                ),
                call!(
                    "crypto.hashDigest",
                    [Type::CryptoHash, Type::String],
                    Type::String,
                    "crypto_hash_digest_string_handle"
                ),
                // `.copy()` forks the running state.
                call!(
                    "crypto.hashCopy",
                    [Type::CryptoHash],
                    Type::CryptoHash,
                    "crypto_hash_copy"
                ),
                // `.digest()` without an encoding returns the raw Buffer.
                call!(
                    "crypto.hashDigestBuffer",
                    [Type::CryptoHash],
                    Type::bytes(),
                    "crypto_hash_digest_buffer"
                ),
            ],
            "Fused and materialized createHash/Bun.CryptoHasher handles preserve ordered string/byte updates and digest encoding through the native Rust digest table",
            &[
                "tests/corpus/4977-crypto-hash-json-chain.ts",
                "tests/corpus/5255-crypto-hash-multiple-updates.ts",
                "tests/corpus/rust-bun-file-text/hash.ts",
            ],
        ),
        Api::native(
            "crypto",
            "createSign",
            Lowering::Special,
            vec![
                call!(
                    "crypto.signNew",
                    [Type::String],
                    Type::CryptoSign,
                    "crypto_sign_new"
                ),
                call!(
                    "crypto.signUpdateString",
                    [Type::CryptoSign, Type::String],
                    Type::CryptoSign,
                    "crypto_sign_update_string"
                ),
                call!(
                    "crypto.signUpdateBytes",
                    [Type::CryptoSign, Type::bytes()],
                    Type::CryptoSign,
                    "crypto_sign_update_bytes"
                ),
                Builtin {
                    ir: "crypto.signFinalString",
                    args: vec![Type::CryptoSign, Type::Dyn, Type::String],
                    result: Type::String,
                    implementation: Implementation::NativeHelper("native_crypto_sign_string"),
                },
                Builtin {
                    ir: "crypto.signFinalBytes",
                    args: vec![Type::CryptoSign, Type::Dyn],
                    result: Type::bytes(),
                    implementation: Implementation::NativeHelper("native_crypto_sign_bytes"),
                },
            ],
            "Native RSA-SHA256 signer with PEM private keys; unsupported key and algorithm variants are rejected",
            &["tests/corpus/5511-crypto-sign/main.cjs"],
        ),
        Api::native(
            "crypto",
            "createPrivateKey",
            Lowering::Special,
            vec![call!(
                "crypto.privateKeyPkcs8Pem",
                [Type::String],
                Type::String,
                "crypto_private_key_pkcs8_pem"
            )],
            "Fused createPrivateKey(PKCS1 PEM).export({ type: 'pkcs8', format: 'pem' }) conversion backed by native DER/PEM handling. Materialized KeyObject identity and other input/export formats remain fenced",
            &["tests/corpus/5088-crypto-private-key-export.js"],
        ),
        // Fused `createHmac(alg, key).update(data).digest([enc])` chains lower
        // natively (frontend crypto chain); a standalone Hmac object (ssh2's
        // per-packet MAC) is session-time state that is not ported yet.
        Api::native(
            "crypto",
            "createHmac",
            Lowering::Direct,
            vec![Builtin {
                ir: "crypto.createHmacRefused",
                args: vec![Type::Dyn, Type::Dyn, Type::Dyn],
                result: Type::Dyn,
                implementation: Implementation::NativeHelper("native_crypto_create_hmac"),
            }],
            "Fused createHmac chains are native; a standalone Hmac object throws JSR1031",
            &[
                "tests/corpus/rust-native-crypto-digest-buffer/main.cjs",
                "tests/corpus/rust-native-require-destructure-special/main.cjs",
            ],
        ),
        Api::native(
            "crypto",
            "timingSafeEqual",
            Lowering::Direct,
            vec![call!(
                "crypto.timingSafeEqual",
                [Type::bytes(), Type::bytes()],
                Type::Bool,
                "crypto_timing_safe_equal"
            )],
            "Constant-time comparison of two Buffer/Uint8Array views with Node's length RangeError",
            &["tests/corpus/rust-native-crypto-digest-buffer/main.cjs"],
        ),
    ]
}

pub(super) fn internal() -> Vec<Builtin> {
    vec![
        call!(
            "crypto.rsaPkcs1Sha256",
            [Type::String, Type::bytes(), Type::bytes()],
            Type::bytes(),
            "crypto_rsa_pkcs1_sha256"
        ),
        // Fused createHmac(algorithm, stringKey).update(text).digest(enc).
        call!(
            "crypto.hmacStringKey",
            [Type::String, Type::String, Type::String, Type::String],
            Type::String,
            "crypto_hmac_digest_string_key"
        ),
        // Fused createHmac(algorithm, key).update(data).digest([enc]) with
        // byte key/data (string inputs are UTF-8 encoded by the frontend).
        call!(
            "crypto.hmacBytes",
            [Type::String, Type::bytes(), Type::bytes(), Type::String],
            Type::String,
            "crypto_hmac_digest_bytes"
        ),
        call!(
            "crypto.hmacBytesBuffer",
            [Type::String, Type::bytes(), Type::bytes()],
            Type::bytes(),
            "crypto_hmac_buffer"
        ),
    ]
}
