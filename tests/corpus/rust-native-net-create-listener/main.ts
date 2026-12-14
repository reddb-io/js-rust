// @rust-only
// @no-engine
import { createConnection } from "node:net";
import { createServer } from "node:http";

const order: string[] = [];
function host(): string {
  order.push("host");
  return "127.0.0.1";
}
function listener(cb: () => void): () => void {
  order.push("listener");
  return cb;
}

const server = createServer((_request, response) => response.end("local"));
server.listen(0, "127.0.0.1", () => {
  const address = server.address();
  const port = typeof address === "object" && address !== null ? address.port : 0;
  const socket = createConnection({ host: host(), port }, listener(() => {
    order.push("connected");
    socket.destroy();
  }));
  order.push("returned");
  socket.once("close", () => {
    order.push("closed");
    console.log(order.join(" > "));
    server.close();
  });
});
