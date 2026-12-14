import { createSignal } from "./signal.js"
type Job = { id: number, error?: Error }
const [jobs, setJobs] = createSignal<Job[]>([])
export { jobs, setJobs }
