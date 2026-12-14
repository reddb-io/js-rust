interface Counts {
  passed: number;
  warnings: number;
  errors: number;
  infos: number;
  notApplicable: number;
  suggestions: number;
}

const issues: Record<string, Counts> = {};
let reads = 0;
function key() {
  reads++;
  return "seo";
}

function update(category: string): void {
  if (!issues[category]) {
    issues[category] = { passed: 0, warnings: 0, errors: 0, infos: 0, notApplicable: 0, suggestions: 0 };
  }
  const alias = issues[category];
  const first = issues[key()].passed++;
  const second = ++issues[key()].warnings;
  const third = issues[category].errors--;
  const fourth = --issues[category].infos;
  issues[category].notApplicable++;
  issues[category]["suggestions"]++;
  console.log(first, second, third, fourth, reads);
  console.log(alias.passed, alias.warnings, alias.errors, alias.infos, alias.notApplicable, alias.suggestions);
}

update("seo");
update("seo");
try {
  issues["missing"].passed++;
} catch (error) {
  console.log(error instanceof TypeError);
}
