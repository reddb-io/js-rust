// @rust-only
// @no-engine
abstract class Extractor {
  abstract extract(input: string): unknown;
}
class Live extends Extractor {
  async extract(input: string): Promise<unknown> {
    if (!input) throw new Error("missing");
    return "async " + input;
  }
}
class Cached extends Extractor {
  extract(input: string): unknown {
    if (!input) throw new Error("empty");
    return "sync " + input;
  }
}

function run(extractor: Extractor, input: string): unknown {
  return extractor.extract(input);
}

async function exercise() {
  const live = new Live();
  const pending = run(live, "value");
  console.log("before", run(new Cached(), "hit"));
  console.log("after", await pending);
  try {
    const rejected = run(live, "");
    console.log("returned");
    await rejected;
  } catch (err: any) { console.log("rejected", err.message); }
  try { run(new Cached(), ""); }
  catch (err: any) { console.log("thrown", err.message); }
}
exercise();
export {};
