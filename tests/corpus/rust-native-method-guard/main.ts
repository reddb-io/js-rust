// @rust-only
// @no-engine
class Options {
  opts(): Record<string, string> {
    console.log("read")
    return { name: "base" }
  }
}
class Child extends Options {
  opts(): Record<string, string> {
    return { name: "child" }
  }
}
function get(o: Options) {
  console.log('get')
  return o
}
function inspect(o: Options) {
  // @ts-expect-error TS2774 flags a guard on a required method.
  const value = get(o).opts ? o.opts() : {}
  console.log(value.name)
}
inspect(new Options())
inspect(new Child())
