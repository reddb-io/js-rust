export function createSignal(value) {
  return [() => value, next => { value = typeof next === "function" ? next(value) : next }]
}
