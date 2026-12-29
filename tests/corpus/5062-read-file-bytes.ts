// @ts-nocheck
import { readFileSync } from "node:fs";

const data = readFileSync(import.meta.filename);
console.log(data.length > 0);
