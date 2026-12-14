// @rust-only
// @no-engine
import { jobs, setJobs } from "./hooks.ts"
function show() {
  const allJobs = jobs()
  console.log(allJobs.length, allJobs[0]?.id)
}
show()
setJobs([{ id: 7 }])
show()
setJobs([])
show()
