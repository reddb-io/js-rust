// File streams with the types of `@types/node`.
import { createReadStream, createWriteStream, mkdtempSync, readFileSync, rmSync, ReadStream } from 'node:fs';
import * as fs from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pipeline } from 'node:stream/promises';

const dir = mkdtempSync(join(tmpdir(), 'js-rust-fs-'));
const file = join(dir, 'lines.txt');

function save(name: string, lines: string[]): Promise<number> {
  return new Promise((resolve, reject) => {
    const target = createWriteStream(name, { flags: 'w' });
    target.on('error', reject);
    target.on('finish', () => resolve(target.bytesWritten));
    for (const line of lines) target.write(`${line}\n`);
    target.end();
  });
}
async function main(): Promise<void> {
  console.log('saved', await save(file, ['one', 'two', 'three']));
  const chunks: Buffer[] = [];
  for await (const chunk of createReadStream(file)) chunks.push(chunk as Buffer);
  console.log(Buffer.concat(chunks).toString());
  await pipeline(createReadStream(file), createWriteStream(join(dir, 'copy.txt')));
  console.log(readFileSync(join(dir, 'copy.txt'), 'utf8').length);
  const stream: ReadStream = fs.createReadStream(file, { encoding: 'utf8', start: 4 });
  stream.on('data', (chunk) => console.log('data', JSON.stringify(chunk)));
  await new Promise<void>((resolve) => stream.on('close', () => resolve()));
  console.log(stream.bytesRead, stream instanceof ReadStream);
  try {
    for await (const chunk of createReadStream(join(dir, 'none'))) console.log(chunk);
  } catch (error) {
    console.log((error as NodeJS.ErrnoException).code);
  }
  rmSync(dir, { recursive: true });
}
void main();
