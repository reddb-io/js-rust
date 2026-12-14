// @rust-only
// @no-engine
type Entry = { path: string; params: string[]; dynamic: boolean };
type Candidate = { path: string; params: string[] };
function index(paths: string[]) {
    let compiled: Entry[] | null = null;
    let cached: { length: number } | null = null;
    function compile(): Entry[] {
        console.log('compile', paths.length);
        return paths.map(path => ({ path, params: [path], dynamic: false }));
    }
    return {
        candidates(): Candidate[] {
            if (!compiled || !cached || cached.length !== paths.length) {
                compiled = compile();
                cached = { length: paths.length };
            }
            return compiled;
        }
    };
}
const paths = ['/a'];
const routes = index(paths);
const first = routes.candidates();
first[0].path = '/updated';
console.log(routes.candidates() === first, routes.candidates()[0].path);
paths.push('/b');
console.log(routes.candidates() === first, routes.candidates()[1].path);
