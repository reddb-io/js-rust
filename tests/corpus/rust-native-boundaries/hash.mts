// @ts-nocheck
// @rust-only
// @no-engine
import { createHash } from 'node:crypto';
const hash = createHash('sha256');
console.log(typeof hash);
