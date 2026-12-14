// @rust-only
// @no-engine
interface Item { id: number; label: string }
function project(rows: Item[] | undefined): { id: number }[] {
    if (!rows) return [];
    return rows;
}
const values = [{ id: 1, label: 'a' }];
const view = project(values);
console.log(view === values, project(undefined).length);
view[0].id = 9;
console.log(values[0].id, values[0].label);
values.push({ id: 2, label: 'b' });
console.log(view.length, view[1].id);
