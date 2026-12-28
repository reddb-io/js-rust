class Protocol {
  run(value) {
    return this.serializer.write(value);
  }
}
class JsonWriter {
  write(value) {
    return "json:" + value;
  }
}
class CborWriter {
  write(value) {
    return "cbor:" + value;
  }
}
function pick(kind) {
  return kind === "json" ? new JsonWriter() : new CborWriter();
}
class Rpc extends Protocol {
  serializer = pick("json");
}
class Cbor extends Protocol {
  serializer = pick("cbor");
}
console.log(new Rpc().run(1), new Cbor().run(2));
console.log(new Rpc().serializer.write(3));
