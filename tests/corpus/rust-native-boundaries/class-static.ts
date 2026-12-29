// @rust-only
// @no-engine
class Receiver {
  static self() { console.log('effect'); return this; }
}
console.log(Receiver.self() === Receiver);

class Factory {
  static extend() { return class extends this {}; }
}
const Child = Factory.extend();
console.log(new Child() instanceof Factory);

class Utility { static f() { return 1; } }
class Derived extends Utility {}
const method = Utility.f;
const alias = Utility;
const direct: any = Utility;
const inherited: any = Derived;
console.log(method(), alias.f());
console.log(direct.f, inherited.f);

class Overloaded {
  static echo(value: string): string;
  static echo(value: number): number;
  static echo(value: any): any { return value; }
}
console.log(Overloaded.echo(1), Overloaded.echo('two'));
