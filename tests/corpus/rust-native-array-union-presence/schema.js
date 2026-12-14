import { parseDef, parseAny } from "./helpers.js";

export const optional = (input) => {
  const inner = parseDef(input);
  return inner ? { anyOf: [{ not: parseAny() }, inner] } : parseAny();
};
