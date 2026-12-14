// @rust-only
// @no-engine
type Config = { port: number, protoPath: string | string[] }
class App {
  configure(c: Config) {
    console.log(c.port, Array.isArray(c.protoPath) ? c.protoPath.join(',') : c.protoPath)
    c.protoPath = "edited"
  }
}
export function apply(app: App, value: Partial<Config> & { enabled: boolean }) {
  const { enabled, ...c } = value
  if (c.port !== undefined && c.protoPath !== undefined) {
    app.configure(c as Config)
    console.log(c.protoPath)
  }
}
apply(new App(), { enabled: true, port: 8, protoPath: "path" })
apply(new App(), { enabled: true, port: 9, protoPath: ["a", "b"] })
apply(new App(), { enabled: true, port: 1 })
