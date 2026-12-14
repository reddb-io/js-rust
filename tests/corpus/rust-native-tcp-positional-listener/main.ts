// @rust-only
// @no-engine
import { createServer } from "node:http"
import { connect, createConnection } from "node:net"

const server = createServer(() => {})
server.listen(0, "127.0.0.1", () => {
  const address = server.address()
  const port = typeof address === "object" && address !== null ? address.port : 0
  const events: string[] = []
  function getPort() { events.push("port"); return port }
  function getHost() { events.push("host"); return "127.0.0.1" }
  const first = connect(getPort(), getHost(), () => {
    events.push("connected")
    first.end()
    const next = createConnection(port, "127.0.0.1", () => {
      events.push("again")
      next.destroy()
      console.log(events.join(","))
      server.close()
    })
  })
  events.push("scheduled")
})
