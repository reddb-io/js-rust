// @rust-only
// @no-engine
const bytes = new Uint8Array(8);
const view = new DataView(bytes.buffer);
const value: unknown = view;
console.log(value);
console.log(Object.keys(view));
const erased: any = view;
console.log(Object.keys(erased), Object.hasOwn(erased, '\0js-rust.dataview.storage'));
console.log(erased['\0js-rust.dataview.storage']);
console.log(view.getBigUint64(0));
