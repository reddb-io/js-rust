interface Context {
  count: number
  read(): string
}
export function invoke(ctx: Context) {
  ctx.count++
  return ctx.read()
}

export function inspect(ctx: Context, labels: string[]) {
  return labels.join(',') + ':' + ctx.read()
}
