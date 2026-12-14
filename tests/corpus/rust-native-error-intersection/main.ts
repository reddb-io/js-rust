// @rust-only
// @no-engine
type Retry = Error & {
  attempts?: number;
  retryCount?: number;
  transport?: string;
  details?: { blocked: boolean; code?: number };
};

function fail(lastError: unknown, count: number): never {
  const wrapped = (lastError instanceof Error ? lastError : new Error("fallback")) as Retry;
  wrapped.attempts = count;
  wrapped.retryCount = count - 1;
  wrapped.transport = "http";
  if (count > 1) wrapped.details = { blocked: true, code: count };
  throw wrapped;
}

function show(input: unknown, n: number): void {
  try {
    fail(input, n);
  } catch (caught) {
    const result = caught as Retry;
    console.log(caught === input, caught instanceof Error, result.name, result.message);
    console.log(result.attempts, result.retryCount, result.transport,
      result.details?.blocked, result.details?.code);
  }
}

const first = new Error("original");
show(first, 3);
show("offline", 1);
console.log((first as Retry).attempts);
export {};
