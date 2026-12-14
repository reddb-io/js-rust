// @rust-only
// @no-engine
async function sum(n: number) {
  let total = await Promise.resolve(1)
  if (n > 0) total += 1
  if (n > 1) total += 2
  if (n > 2) total += 3
  if (n > 3) total += 4
  if (n > 4) total += 5
  if (n > 5) total += 6
  if (n > 6) total += 7
  if (n > 7) total += 8
  if (n > 8) total += 9
  if (n > 9) total += 10
  if (n > 10) total += 11
  if (n > 11) total += 12
  console.log("joined", total)
  if (n > 10) return
  if (n === 7) total += await Promise.resolve(3)
  const step = await Promise.resolve(2)
  console.log(total + step)
}
sum(7)
sum(12)
