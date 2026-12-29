// @rust-only
// @no-engine
for (let i = 0; (() => i < 2)(); i++) console.log('condition', i);
for (let i = 0; i < 2; (() => i++)()) console.log('update', i);
