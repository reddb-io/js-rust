// @ts-nocheck
// @rust-only
// @no-engine
import { appendFileSync, writeFileSync } from 'node:fs';
appendFileSync(1, 'stdout');
appendFileSync(2, 'stderr');
writeFileSync(1, 'one');
writeFileSync(2, 'two');
