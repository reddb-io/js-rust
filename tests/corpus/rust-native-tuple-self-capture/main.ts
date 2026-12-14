// @rust-only
// @no-engine
type Input = { clear: () => void, submit: (text: string) => void }
function createInput(submit: (text: string) => void): Input {
  return { clear: () => console.log('clear'), submit }
}
function state<T>(x: T): [() => T] {
  return [() => x]
}
function run() {
  const [input] = state(createInput((text) => {
    if (!text.trim()) return
    input().clear()
    console.log(text)
  }))
  input().submit('')
  input().submit('ok')
}
run()
