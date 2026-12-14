// Recreate the original 35-entry survey from local, dependency-ready checkouts.
// Write the manifest to stdout so the user controls the scratch directory.
import { realpathSync, statSync } from "node:fs";
import { basename, join } from "node:path";

const [recker, raffel, redskilled, skills, redDev] = process.argv.slice(2);
if (process.argv.length !== 7) {
  throw new Error("Expected five checkout paths in order: recker raffel redskilled red-skills red-dev");
}

const entries = [];
function add(name, root, sources) {
  const file = path => {
    const result = realpathSync(join(root, path));
    if (!statSync(result).isFile()) throw new Error("Expected a regular file at " + result);
    return result;
  };
  const project = file("tsconfig.json");
  for (const [index, source] of sources.entries()) {
    entries.push({
      name: [name, String(index + 1).padStart(2, "0"), basename(source)].join("-"),
      input: file("src/" + source + ".ts"),
      project,
      scope: index === 0 ? "application-entry" : "module-entry",
    });
  }
}

// Keep the package's distribution entry first, then four independent modules.
add("recker", recker, ["cli/bootstrap", "ai/adaptive-timeout", "ai/client-ai", "ai/client", "ai/index"]);
add("raffel", raffel, ["mcp/cli", "adapters/grpc", "adapters/http", "adapters/index", "adapters/jsonrpc"]);
add("red-skills-release", join(redskilled, "apps/release"), [
  "cli", "changeset-queue", "github-release-adapter", "release-artifacts", "release-engine",
]);
add("redskilled", join(skills, "apps/redskilled"), [
  "cli", "daemon", "memory-sampler", "demand-loop", "worker-launch",
]);
add("brain", join(skills, "apps/brain"), ["cli", "store", "mcp-server", "runtime", "resident-brain"]);
add("rsp", join(skills, "apps/rsp"), ["cli", "test-wrapper", "git-wrapper", "elision-store/store", "mcp-server"]);
add("red-dev", redDev, ["main", "agents", "alacritty", "blesh", "cli"]);

process.stdout.write(JSON.stringify({ entries }, null, 2) + "\n");
