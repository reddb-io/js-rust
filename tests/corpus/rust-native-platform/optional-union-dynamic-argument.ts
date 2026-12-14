type Options = { maxKeys: number }
function config(driver: "memory", options?: Options): number
function config(driver: "other", options: string): number
function config(driver: string, options?: Options | string): number {
  if (typeof options === "string") return options.length
  return options ? options.maxKeys : 0
}
function read(n: number): number {
  const options = n ? { maxKeys: n } : undefined
  return config("memory", options)
}
console.log(read(7), read(0), config("other", "abc"))
