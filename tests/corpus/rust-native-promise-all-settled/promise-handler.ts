// @rust-only
// @no-engine
export {};
type Answer = { text: string };
type Service = { handle: (input: string) => Answer | Promise<Answer> };
function request(service: Service, input: string): Promise<Answer> {
  return Promise.resolve(service.handle(input));
}
const sync: Service = { handle: (text: string) => ({ text }) };
const asyncService: Service = { handle: async (text: string) => ({ text }) };
function wrap(fn: Service["handle"]): Service {
  return { handle: async (input) => fn(input) };
}
async function run(): Promise<void> {
  console.log((await request(sync, "sync")).text);
  console.log((await request(asyncService, "async")).text);
  console.log((await request(wrap(sync.handle), "wrapped sync")).text);
  console.log((await request(wrap(asyncService.handle), "wrapped async")).text);
  const failing = wrap(async (input) => { throw new Error(input); });
  try {
    await request(failing, "rejected");
  } catch (error) {
    console.log(error instanceof Error && error.message);
  }
}
run();
