//! Reuse post-normalization function bodies in place from the last Rust
//! sidecar. Only the index is new. Never load a second full Rust program.
use crate::{emit::RustFunctionRange, ir::Function};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Index {
    abi: String,
    bodies: Vec<Body>,
}

#[derive(Serialize, Deserialize)]
struct Body {
    key: String,
    range: Range<usize>,
    checksum: String,
}

pub(crate) struct Bodies {
    previous: Option<(Index, File)>,
    next: Index,
    reused: usize,
}

impl Bodies {
    pub(super) fn new(index: Option<Index>, root: &Path) -> Self {
        Self {
            previous: index.and_then(|i| Some((i, File::open(root.join("program.rs")).ok()?))),
            next: Index::default(),
            reused: 0,
        }
    }

    pub(crate) fn begin(&mut self, abi: String) {
        if self.previous.as_ref().is_some_and(|(i, _)| i.abi != abi) {
            self.previous = None;
        }
        self.next.abi = abi;
    }

    pub(crate) fn append(
        &mut self,
        function: &Function,
        out: &mut String,
        capture_errors: bool,
    ) -> bool {
        // Stack sites read the original source, even if their IR is stable.
        // Emit those bodies afresh to record the reads for the next build.
        let mut reads_source = false;
        if capture_errors {
            function.visit_expressions(&mut |expr| {
                reads_source |= matches!(expr, crate::ir::Expr::LibCall { r#fn, .. } if matches!(r#fn.as_str(), "error.new" | "error.ctor"));
            });
        }
        let mut hasher = blake3::Hasher::new();
        serde_json::to_writer(&mut hasher, &(function, function.rest)).expect("function IR");
        let key = hasher.finalize().to_hex().to_string();
        let index = self.next.bodies.len();
        self.next.bodies.push(Body {
            key,
            range: 0..0,
            checksum: String::new(),
        });
        let Some((old, reader)) = &mut self.previous else {
            return false;
        };
        let Some(body) = old.bodies.get(index) else {
            return false;
        };
        if reads_source || body.key != self.next.bodies[index].key || body.range.is_empty() {
            return false;
        }
        let start = out.len();
        let len = body.range.len();
        if reader
            .seek(SeekFrom::Start(body.range.start as u64))
            .is_ok()
            && reader.take(len as u64).read_to_string(out).ok() == Some(len)
            && blake3::hash(&out.as_bytes()[start..]).to_hex().as_str() == body.checksum
        {
            self.reused += 1;
            true
        } else {
            out.truncate(start);
            false
        }
    }

    // Adapter pruning shifts the byte ranges. Save only their final positions.
    pub(crate) fn finish(&mut self, output: &str, ranges: &[RustFunctionRange]) {
        assert_eq!(self.next.bodies.len(), ranges.len());
        for (body, range) in self.next.bodies.iter_mut().zip(ranges) {
            body.range = range.start..range.end;
            body.checksum = blake3::hash(&output.as_bytes()[body.range.clone()])
                .to_hex()
                .to_string();
        }
        super::log(format_args!(
            "function bodies reused={} emitted={}",
            self.reused,
            ranges.len() - self.reused
        ));
    }

    pub(super) fn into_index(self) -> Index {
        self.next
    }
}
