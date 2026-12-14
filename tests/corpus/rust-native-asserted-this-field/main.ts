class ChannelError extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message);
    this.name = "ChannelError";
    if (options?.cause !== undefined) {
      (this as { cause?: unknown }).cause = options.cause;
    }
  }
}
const cause = new Error("inner");
const err = new ChannelError("outer", { cause });
console.log(err.name, err.message, err.cause === cause);
console.log(new ChannelError("empty").cause === undefined);
