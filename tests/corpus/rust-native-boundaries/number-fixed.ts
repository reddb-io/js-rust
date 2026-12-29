// @rust-only
// @no-engine
try {
  console.log(('1' as unknown as number).toFixed(2));
} catch (error) {
  console.log(error instanceof TypeError);
}
