// @rust-only
// @no-engine
interface Options {
  description?: string
  type?: string
}
export function validate(config: unknown): Options {
  if (config === undefined || typeof config === "string") {
    return typeof config === "string" ? { description: config } : {}
  }
  return config as Options
}
function option(config: Options) {
  const result = validate(config)
  return result.description
}
console.log(option({description: "object"}))
console.log(option({}))
