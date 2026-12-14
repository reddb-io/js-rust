// @rust-only
// @no-engine
type LocationData = { note?: string; add?: { id: number } };
const table: Record<string, LocationData> = { ok: { note: 'kept' } };
function key(value: string): string { console.log(value); return value; }
function payload() { console.log('value'); return { id: 42 }; }
function update(name: string) {
    (table[key(name)] as Record<string, { id: number }>)[key('add')] = payload();
}
update('ok');
console.log(table.ok.note, table.ok.add?.id);
try { update('missing'); } catch (error) { console.log(error instanceof TypeError); }
