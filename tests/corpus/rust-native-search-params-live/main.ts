// @rust-only
// @no-engine
const params = new URLSearchParams('k=a+b&k=c');
const form = new FormData();
for (const [key, value] of params) {
    form.append(key, value);
    if (value === 'c') params.append('k', 'd');
    console.log(key, value);
}
console.log(params.getAll('k').join('|'), form.getAll('k').join('|'));
for (const key of params.keys()) console.log(key);
for (const value of params.values()) console.log(value);
