class Paragraph {
  reads = 0;
  get text(): string { this.reads++; return "BASE"; }
}
class Heading extends Paragraph {
  override get text(): string { this.reads++; return "TITLE"; }
}
function select(kind: number): Paragraph | null {
  if (kind === 2) return new Heading();
  return kind === 1 ? new Paragraph() : null;
}
function display(kind: number) {
  const node = select(kind);
  console.log(node?.text?.toLowerCase() || "missing", node?.reads ?? 0);
}
display(0);
display(1);
display(2);
