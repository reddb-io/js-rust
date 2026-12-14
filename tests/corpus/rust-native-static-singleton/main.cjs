'use strict'
class Focus {
  static instance = null
  static getInstance() {
    if (!Focus.instance) Focus.instance = new Focus()
    return Focus.instance
  }
}
console.log(Focus.instance === null)
const first = Focus.getInstance()
console.log(first instanceof Focus, first === Focus.getInstance())
Focus.instance = null
console.log(first !== Focus.getInstance())
