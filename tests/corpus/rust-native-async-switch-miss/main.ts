// @rust-only
// @no-engine
async function select(id: string) {
  const first = await Promise.resolve("start")
  switch (id) {
    case "alias":
    case "go":
      console.log(first, await Promise.resolve("go"))
      return
    case "fall":
      console.log(await Promise.resolve("fall"))
    case "stop":
      console.log(await Promise.resolve("break"))
      break
  }
  console.log("after", await Promise.resolve(id))
}
async function main() {
  await select("alias")
  await select("go")
  await select("fall")
  await select("stop")
  await select("miss")
}
main()
