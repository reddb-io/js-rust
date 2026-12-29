// @ts-nocheck
// @rust-only
// @no-engine
async function load() { const name = 'node:path'; return await import(name); }
async function main() {
  const name = 'node:path';
  void import(name);
  console.log((await import(name)).basename('a/b'));
  console.log((await load()).basename('a/c'));
}
void main();
