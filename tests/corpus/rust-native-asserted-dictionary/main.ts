// @rust-only
// @no-engine
interface Command {
  name: string;
  commands?: Record<string, Command>;
}
const stream: Command = { name: "stream", commands: { hls: { name: "hls" } } };
function pick(root: Command): Command {
  return { name: "cli", commands: { play: root.commands!.hls } };
}
const cli = pick(stream);
console.log(cli.commands!.play.name, cli.commands!.play === stream.commands!.hls);
try {
  pick({ name: "empty" });
} catch (err) {
  console.log(err instanceof TypeError);
}
