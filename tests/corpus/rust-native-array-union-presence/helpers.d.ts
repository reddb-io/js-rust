import type { Schema } from "./schema.js";
export declare function parseDef(input: string): Schema | undefined;
export declare function parseAny(): { $ref?: string };
