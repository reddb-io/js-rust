// @rust-only
// @no-engine
type Inbound = { inbound?: string; outbound?: string; auth?: number };
type Outbound = { inbound?: string; outbound?: string; topic: string };
interface Endpoint { messages?: Inbound | Outbound }
function bind(endpoint: Endpoint) {
    endpoint.messages!.inbound = 'in';
    endpoint.messages!.outbound = 'out';
    console.log(endpoint.messages?.inbound, endpoint.messages?.outbound);
}
bind({ messages: { auth: 3 } });
bind({ messages: { topic: 'send' } });
try { bind({}); } catch (error) { console.log('missing', error instanceof TypeError); }
