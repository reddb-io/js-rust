async function getValue(): Promise<string> {
  return "record";
}

function encodeRecord(value: string): string {
  return value.toUpperCase();
}

async function handle(found: boolean): Promise<string> {
  if (found) return encodeRecord(await getValue());
  return "missing";
}

function encodeWithDefault(value: string, suffix: string = value): string {
  return value.toUpperCase() + ":" + suffix;
}

async function select(command: string): Promise<string> {
  switch (command) {
    case "alias":
    case "read":
      return encodeRecord(await getValue());
    case "block": {
      const pending = getValue();
      return encodeWithDefault(await pending);
    }
    default:
      return encodeRecord(await Promise.resolve("other"));
  }
}

function text(content: unknown, structuredContent: unknown = content) {
  console.log("text", content === structuredContent);
  return { label: "payload", structuredContent };
}

async function fail(): Promise<string> {
  throw "rejected";
}

async function erased(command: string): Promise<unknown> {
  switch (command) {
    case "ok":
      return text(await getValue());
    default:
      return text(await fail());
  }
}

async function projected(): Promise<{ label: string }> {
  return text(await getValue());
}

async function main(): Promise<void> {
  console.log(await handle(true));
  console.log(await handle(false));
  console.log(await select("alias"));
  console.log(await select("read"));
  console.log(await select("block"));
  console.log(await select("other"));
  const pending = erased("ok");
  console.log("suspended");
  const response = await pending;
  console.log(JSON.stringify(response));
  const view = await projected();
  console.log(view.label);
  void erased("fail").then(
    () => console.log("unexpected fulfillment"),
    (reason) => console.log("rejected", reason === "rejected"),
  );
}

main();
