// @rust-only
// @no-engine
function run(): void {
  const box = { value: 0 };
  let x = 0;
  console.log(x = box.value = 2);
  console.log(x, box.value);
}
run();
