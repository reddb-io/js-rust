// @rust-only
// @no-engine
type Progress = (bytes: number) => void;
type Options = { upload: Progress | null; download?: Progress };
class Transfer {
    upload: Progress | null;
    download?: Progress;
    constructor(options: Options) {
        this.upload = options.upload;
        this.download = options.download;
    }
    copy(): Options {
        return { upload: this.upload, download: this.download };
    }
    clone(): Transfer {
        return new Transfer({ upload: this.upload, download: this.download });
    }
}
const progress: Progress = bytes => console.log(bytes);
const transfer = new Transfer({ upload: progress });
const copy = transfer.copy();
const clone = transfer.clone();
transfer.upload = null;
console.log(copy.upload === progress, copy.download === undefined);
console.log(Object.hasOwn(copy, "download"), transfer.upload === null);
if (copy.upload) copy.upload(42);
console.log(clone.upload === progress, clone.download === undefined);
const cleared = transfer.copy();
console.log(cleared.upload === null, Object.hasOwn(cleared, "upload"));
