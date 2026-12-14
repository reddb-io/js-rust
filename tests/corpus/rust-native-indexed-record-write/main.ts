// @rust-only
// @no-engine
type Operation = { id: string };
type Route = { description?: string; get?: Operation; post?: Operation };
function register(paths: Record<string, Route>, path: string, method: string, op: Operation) {
    if (!paths[path]) paths[path] = {};
    (paths[path] as Record<string, Operation>)[method] = op;
}
const routes: Record<string, Route> = { '/a': { description: 'first' } };
const alias = routes['/a'];
register(routes, '/a', 'get', { id: 'read' });
register(routes, '/b', 'post', { id: 'write' });
console.log(routes['/a'] === alias, alias.description, alias.get?.id, routes['/b'].post?.id);
