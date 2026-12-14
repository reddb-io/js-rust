function probe(value: any, name: string) {
  const method = value[name]
  console.log(typeof method)
  if (typeof method === "function") {
    console.log(method.call(value, "present"), method.call(value, "missing"))
  }
}
probe({ present: undefined }, "hasOwnProperty")
probe({ present: 1, hasOwnProperty: false }, "hasOwnProperty")
probe(Object.create(null), "hasOwnProperty")
