// @rust-only
// @no-engine
interface Planner {
  preview(options: { count?: () => number }): number
}

function create(): Planner {
  return {
    preview({ count } = {}) {
      return count?.() ?? 0
    }
  }
}

const planner = create()
console.log(planner.preview({}), planner.preview({ count: () => 17 }))
