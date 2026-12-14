// @rust-only
// @no-engine
class DetailedError extends Error {
  suggestions: string[]
  constructor(message: string, suggestions: string[]) {
    super(message)
    this.suggestions = suggestions
  }
}

function describe(which: number) {
  let error: Error | null = null
  if (which === 1) error = new Error("plain")
  if (which === 2) error = new DetailedError("detail", ["first", "second"])
  if (which === 3) {
    error = new Error("added")
    ;(error as any).suggestions = ["extra"]
  }
  console.log(error?.message, (error as any)?.suggestions?.length)
}

describe(0)
describe(1)
describe(2)
describe(3)
