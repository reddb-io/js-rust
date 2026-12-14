type Meta = { title?: string; default?: any };
type DateSchema = { type: "string"; format: string } | { anyOf: DateSchema[] };
export type Schema = (
  | { $ref?: string }
  | { not: { $ref?: string } }
  | DateSchema
  | { anyOf: Schema[] }
  | { anyOf: [Schema, { type: "null" }] }
  | { type: "null" }
) & Meta;
export declare const optional: (input: string) => Schema | undefined;
