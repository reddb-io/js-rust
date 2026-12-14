// @rust-only
// @no-engine
import { Box, Text } from './dep.js'
function run(flag) {
  let view
  if (flag) view = Text({ color: 'red' })
  else view = Box({ color: 'blue' })
  console.log(view.type, Array.isArray(view.children))
}
run(true)
run(false)

function render(data) {
  const cells = data.map((item, index) => {
    if (item.value > 1) {
      return Box({ color: 'blue' })
    } else if (item.value === 1) {
      return Text({ color: 'red' })
    } else {
      return Box({ color: 'gray' })
    }
  })
  console.log(cells.length, cells[0].type, cells[1].type, cells[2].type)
}
render([{ value: 2 }, { value: 1 }, { value: 0 }])
