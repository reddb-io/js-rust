export function parseDef(input) {
  return input ? { $ref: input } : undefined;
}

export function parseAny() {
  return {};
}
