export type Handler = (value: number) => number;
const selected = new WeakSet<Handler>();

export function select(handler: Handler): void {
  selected.add(handler);
}

export function isSelected(handler: Handler): boolean {
  return selected.has(handler);
}
