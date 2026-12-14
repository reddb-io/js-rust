// @rust-only
// @no-engine
async function main() {
    const bytes = new Uint8Array([97, 98]);
    const blob = new Blob([bytes.buffer, 'cd', new Blob(['ef'])], { type: 'Text/Plain' });
    bytes[1] = 65;
    console.log(blob.size, blob.type, await blob.text());
    const part = blob.slice(1, -1, 'TEXT/HTML');
    console.log(part.size, part.type, await part.text());
    console.log(blob.slice(4, 2).size, blob.slice(-100, 100).size);
}
main();
