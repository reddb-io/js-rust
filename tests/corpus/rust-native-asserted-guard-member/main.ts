// @rust-only
// @no-engine
interface Envelope { id: string; payload: unknown; meta: { key: string } }
function status(result: unknown) {
    if (result && typeof result === 'object' && 'payload' in result) {
        const payload = (result as Envelope).payload;
        if (payload && typeof payload === 'object' && 'code' in payload) {
            console.log(String((payload as { code: unknown }).code));
        }
        console.log((result as Envelope).payload === payload);
    }
}
status({ payload: { code: 201 } });
status({ payload: null });
status({ id: 'missing' });
status(undefined);
