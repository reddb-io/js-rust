// @rust-only
// @no-engine
function* flags(n: number) {
  let total = 0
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
  if (total > 0) yield total
  else yield -1
  if (total > 10) return
  yield total + 1
}

for (const value of flags(0)) console.log("zero", value)
for (const value of flags(3)) console.log("three", value)
for (const value of flags(12)) console.log("all", value)
