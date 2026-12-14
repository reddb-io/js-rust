class Body {
  content: string;

  constructor(content: string) {
    this.content = content;
  }

  get text(): string {
    return this.content;
  }
}

function longest(bodies: Body[]): Body | null {
  if (bodies.length === 0) return null;
  if (bodies.length === 1) return bodies[0];
  return bodies.reduce((prev, curr) =>
    curr.text.length > prev.text.length ? curr : prev
  );
}

const first = new Body("a");
const middle = new Body("abc");
const last = new Body("xyz");
const elements = [first, middle, last];
console.log(longest([]) === null, longest([first]) === first);
console.log(longest(elements) === middle);
const right = elements.reduceRight((prev, curr) =>
  curr.text.length > prev.text.length ? curr : prev
);
console.log(right === last);
const seed = new Body("seed");
const result = elements.reduce((prev, curr) =>
  curr.text.length > prev.text.length ? curr : prev, seed
);
result.content = "changed";
console.log(result === seed, seed.text);
