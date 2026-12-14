// An assigned stack takes precedence over the captured construction site.
const error = new Error('probe');
error.stack = 'Error: probe\n    at custom';
console.log(error.stack.split('\n')[0], typeof error.stack, error.message);
const decorated = new TypeError('bad');
const loose: any = decorated;
loose.hint = 'retry';
console.log(loose.hint, decorated.name, decorated.message);
if (process.argv[2] === 'capture') {
  try {
    const stack = new Error("capture").stack!;
    const frames = stack.split("\n");
    console.log(typeof stack, frames[0], frames[1].slice(-5));
  } catch (caught) {
    console.log((caught as Error & { code?: string }).code, (caught as Error).message);
  }
}
