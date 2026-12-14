interface Options {
  label: string;
  keys?: WeakSet<object>;
  values?: WeakMap<object, string>;
}
export function describe(options: Options): string;
