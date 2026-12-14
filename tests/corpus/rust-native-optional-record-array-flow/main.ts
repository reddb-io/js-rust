import { flag } from "./flag.js";

interface HeadingNode {
  level: number;
  text: string;
  children: HeadingNode[];
}
interface Report {
  headings: {
    tree?: HeadingNode[];
  };
}

function analyze(include: boolean): Report {
  if (!include) return { headings: {} };
  const child: HeadingNode = { level: 2, text: "child", children: [] };
  const root: HeadingNode = { level: 1, text: "root", children: [child] };
  return { headings: { tree: [root] } };
}

function inspect(include: boolean) {
  const report = analyze(include);
  const h = report.headings;
  if (h.tree && h.tree.length > 0) {
    function visit(nodes: typeof h.tree): void {
      if (!nodes) return;
      for (const node of nodes) {
        console.log(node.level, node.text);
        if (node.children.length) visit(node.children);
      }
    }
    visit(h.tree);
  } else {
    console.log("empty");
  }
}
inspect(flag());
inspect(true);
