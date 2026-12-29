// @rust-only
// @no-engine
// @ts-nocheck
function bare(): number { return; }
function read(options: {} = {}) { return options.width; }
console.log(bare(), read());
