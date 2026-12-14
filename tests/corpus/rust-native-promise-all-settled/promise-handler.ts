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
async function run(): Promise<void> {
  console.log((await request(sync, "sync")).text);
  console.log((await request(asyncService, "async")).text);
}
run();
