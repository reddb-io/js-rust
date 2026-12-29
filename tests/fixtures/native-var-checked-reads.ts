// Each number contract below excludes the value stored in its var at the read.
try {
  console.log(read());
} catch (error) {
  console.log('before', (error as Error).name, (error as Error).message);
}
var hoisted = 1;
function read(): number { return hoisted; }

var called: number | undefined = 1;
function clear(): void { called = undefined; }
if (called !== undefined) {
  clear();
  try {
    console.log(called as number);
  } catch (error) {
    console.log('call', (error as Error).name, (error as Error).message);
  }
}

var mapped: number | undefined = 1;
if (mapped !== undefined) {
  const items = [1].map(item => { mapped = undefined; return item; });
  try {
    console.log(mapped as number);
  } catch (error) {
    console.log('map', (error as Error).name, (error as Error).message);
  }
}

function run(arg: number | null): void {
  var arg: number | null;
  const reset = (): void => { arg = null; };
  if (arg !== null) {
    reset();
    try {
      console.log(arg as number);
    } catch (error) {
      console.log('null', (error as Error).name, (error as Error).message);
    }
  }
}
run(1);
