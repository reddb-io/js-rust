// @rust-only
// @no-engine
interface JsonSchema {
  type?: string;
  properties?: Record<string, unknown>;
  required?: string[];
  [key: string]: unknown;
}
interface Basic {
  _def: unknown;
  parse: (data: unknown) => unknown;
  [key: string]: unknown;
}
interface Convertible {
  toJSONSchema: () => Record<string, unknown>;
  parse: (data: unknown) => unknown;
  [key: string]: unknown;
}
type Schema = Basic | Convertible | JsonSchema;

function validate(schema: Schema | undefined, data: unknown): unknown {
  if (schema === undefined) return data;
  const typed: Schema = schema;
  if (typeof (typed as Record<string, unknown>).parse === "function") {
    return (schema as { parse: (d: unknown) => unknown }).parse(data);
  }
  return data;
}

let calls = 0;
function parse(value: unknown): unknown {
  calls++;
  return "parsed " + String(value);
}
const one: Basic = { _def: 1, parse };
const two: Convertible = { toJSONSchema: () => ({}), parse };
const plain: JsonSchema = { type: "string" };
console.log(validate(undefined, "none"), validate(plain, "raw"));
console.log(validate(one, 1), validate(two, "abc"), calls);
const fake: JsonSchema = { type: "string", parse: false };
console.log(validate(fake, 42), calls);
export {};
