// @rust-only
// @no-engine
async function main(): Promise<void> {
  const presets = await import("./presets.ts");
  const skip = ["registry"];
  const names = Object.keys(presets)
    .filter(k => !skip.includes(k) && !k.startsWith("_") && typeof (presets as any)[k] === "function")
    .sort();
  console.log(Object.keys(presets).join(","), names.join(","));
  console.log(Object.values(presets).length, Object.entries(presets).length);
}
main();
