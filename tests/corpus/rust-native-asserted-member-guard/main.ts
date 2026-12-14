// @rust-only
// @no-engine
interface Validator {
  compile: (schema: Record<string, unknown>) => (input: unknown) => boolean;
  validate: (schema: Record<string, unknown>, data: unknown) => boolean;
  errors?: unknown[] | null;
}

function isValidator(value: unknown): value is Validator {
  return value !== null && typeof value === "object" &&
    "compile" in value && typeof (value as Validator).compile === "function" &&
    "validate" in value && typeof (value as Validator).validate === "function";
}

const calls: string[] = [];
function compile() { calls.push("compile"); return () => true; }
function validate() { calls.push("validate"); return true; }
console.log(isValidator(null), isValidator("missing"), isValidator({}));
console.log(isValidator({ compile: 0 }), isValidator({ compile }));
console.log(isValidator({ compile, validate: false }), isValidator({ compile, validate }));
console.log(calls.length);
export {};
