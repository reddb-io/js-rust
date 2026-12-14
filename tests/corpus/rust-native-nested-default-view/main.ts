// @rust-only
// @no-engine
type Literal = { children: { text: string }[] };
type Value = { literal: Literal; value?: never } | { literal?: never; value: unknown };
type Input = { default?: Value };
type Projected = {
    default?: { value: unknown; literal?: never }
            | { value?: never; literal: { children: { text: string; extra?: string }[] } };
};
function register(name: string, input: Input | null, index: Record<string, Projected>) {
    if (!input) return;
    index[name] = input;
    const item = index[name].default;
    if (item?.literal) {
        item.literal.children[0].text = 'changed';
        console.log(input.default?.literal?.children[0].text);
    } else {
        console.log(item?.value);
    }
    console.log(index[name] === input, item === input.default);
}
const fields: Record<string, Projected> = {};
register('one', { default: { literal: { children: [{ text: 'first' }] } } }, fields);
register('two', { default: { value: 42 } }, fields);
register('three', {}, fields);
