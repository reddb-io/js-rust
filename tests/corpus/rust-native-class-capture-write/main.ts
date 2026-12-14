// @rust-only
// @no-engine
let saved: string | undefined;
function setValue(value: string) { saved = value; }
class Reader {
    constructor(value: string) {
        if (!saved) saved = value;
        console.log(saved);
        setValue('changed');
        console.log(saved);
    }
}
new Reader('first');
new Reader('second');
console.log(saved);
