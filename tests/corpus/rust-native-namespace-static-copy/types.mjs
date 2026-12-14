class Base {}
export class Text extends Base {}
Text.create = (item) => "text:" + item;
export class Choice extends Base {}
function choose(item) { return "choice:" + item; }
Choice.create = choose;
export class Record extends Base {
    static create(item) { return "record:" + item; }
}
const s = Text.create;
const c = Choice.create;
const r = Record.create;
export { s as string, c as enum, r as record };
