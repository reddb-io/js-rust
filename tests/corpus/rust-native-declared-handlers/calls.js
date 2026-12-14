export function invoke(handlers) {
  const unary = {request: "first", cancelled: false}
  const stream = {read: () => "second", cancelled: false}
  const reply = value => console.log(value)
  handlers.unary(unary, reply)
  handlers.stream(stream, reply)
  handlers.cancel(unary)
  handlers.close(stream)
  console.log(unary.cancelled)
}
