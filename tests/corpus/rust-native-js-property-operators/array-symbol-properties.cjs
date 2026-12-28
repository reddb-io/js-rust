const marker = Symbol.for("op-event-stream");

function check(schema) {
  const known = schema?.[marker];
  if (known !== undefined) return ["known", known];
  if (Array.isArray(schema) && schema[0] === 9) {
    const [, name] = schema;
    const value = (schema[marker] = Boolean(name.length));
    return ["computed", value];
  }
  return ["none"];
}

const schema = [9, "op"];
console.log(check(schema).join(" "));
console.log(check(schema).join(" "), schema.length, schema[marker]);
console.log(check([1]).join(" "), check(undefined).join(" "));
