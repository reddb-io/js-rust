async function* bytes(data) { yield { data }; }
async function* wrap(get) { for await (const item of get("x")) yield item; }
async function main() { for await (const item of wrap(bytes)) console.log(item.data); }
main();
