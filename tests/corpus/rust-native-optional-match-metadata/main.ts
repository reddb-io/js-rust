// @rust-only
// @no-engine
function position(text: string): number {
  const match = text.match(/(^|\/)(:[^/]+|\*)(?=\/|$)/)
  return match?.index ?? -1
}
console.log(position('/foo/:name'), position('*'), position('/foo'))

const hit = /x/.exec('😀x')
const miss = /y/.exec('xx')
console.log(hit?.index, hit?.['input'], miss?.index, miss?.input)

const globalHits = 'xyx'.match(/x/g)
console.log(globalHits?.['index'], globalHits?.input, globalHits?.length)
