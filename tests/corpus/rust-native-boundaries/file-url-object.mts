// @rust-only
// @no-engine
/// <reference types="node" />
import { fileURLToPath } from 'node:url';
const url = new URL(import.meta.url);
console.log(fileURLToPath(url) === fileURLToPath(import.meta.url));
