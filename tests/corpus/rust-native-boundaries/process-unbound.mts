// @ts-nocheck
// @rust-only
// @no-engine
import p from 'node:process';
const write = p.stderr.write;
try { write('x'); } catch (error) { console.log(error.name); }
p.stderr.write = (text: string) => true;
