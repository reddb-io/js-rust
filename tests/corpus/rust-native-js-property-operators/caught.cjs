// @rust-only
// @no-engine
function describe(payload) {
  try { throw payload; } catch (error) { console.log(`caught ${error}`); }
}
describe("plain");
describe(new Error("broken"));
function decorate(input) {
  try { throw input; } catch (error) {
    const result = Object.assign(error, { message: "updated" });
    console.log(result === input, error.message, result.message);
  }
}
decorate({ message: "original" });
decorate(new Error("original"));
