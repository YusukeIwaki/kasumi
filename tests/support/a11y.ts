// The accessibility-tree golden format. See docs/golden.md.
//
// Both sides are reduced to the same plain tree (AXNode) and rendered as
// indented text, one node per line:
//
//   RootWebArea "Hello"
//     heading "Hello, kasumi" level=1
//       StaticText "Hello, kasumi"

export interface AXNode {
  /** Chromium's role name, e.g. "RootWebArea", "heading", "StaticText". */
  role: string;
  name?: string;
  value?: string;
  properties?: Record<string, string | number | boolean>;
  children?: AXNode[];
}

/** Properties that are part of the golden. Everything else is ignored. */
const PROPERTIES = [
  "checked",
  "disabled",
  "expanded",
  "focused",
  "haspopup",
  "invalid",
  "level",
  "modal",
  "multiline",
  "multiselectable",
  "pressed",
  "readonly",
  "required",
  "selected",
];

/** Roles that depend on exact line breaking, which kasumi does not promise. */
const DROPPED_ROLES = new Set(["InlineTextBox", "LineBreak"]);
/** Structural wrappers: removed (children hoisted) unless they have a name. */
const TRANSPARENT_ROLES = new Set(["generic", "none"]);

/** Converts the result of CDP `Accessibility.getFullAXTree` into an AXNode tree. */
export function fromCdp(nodes: any[]): AXNode {
  const byId = new Map(nodes.map((node) => [node.nodeId, node]));
  const convert = (node: any): AXNode[] => {
    const children = (node.childIds ?? []).flatMap((id: string) => {
      const child = byId.get(id);
      return child ? convert(child) : [];
    });
    if (node.ignored) return children;
    const properties: AXNode["properties"] = {};
    for (const property of node.properties ?? []) properties[property.name] = property.value?.value;
    return [
      {
        role: node.role?.value ?? "unknown",
        name: node.name?.value,
        value: node.value?.value === undefined ? undefined : String(node.value.value),
        properties,
        children,
      },
    ];
  };
  const root = nodes.find((node) => !node.parentId);
  const [tree] = root ? convert(root) : [];
  if (!tree) throw new Error("the accessibility tree has no unignored root");
  return tree;
}

/** Applies the normalization rules that both Chromium's and kasumi's trees go through. */
export function normalize(node: AXNode): AXNode[] {
  if (DROPPED_ROLES.has(node.role)) return [];
  const children = (node.children ?? []).flatMap(normalize);
  if (TRANSPARENT_ROLES.has(node.role) && !node.name) return children;
  return [{ ...node, children }];
}

/** Renders a tree in the golden text format. */
export function format(root: AXNode): string {
  const lines: string[] = [];
  const visit = (node: AXNode, depth: number) => {
    let line = "  ".repeat(depth) + node.role;
    if (node.name) line += ` ${JSON.stringify(node.name)}`;
    if (node.value) line += ` value=${JSON.stringify(node.value)}`;
    for (const key of PROPERTIES) {
      const value = node.properties?.[key];
      if (value === undefined || value === false || value === "false") continue;
      line += value === true || value === "true" ? ` ${key}` : ` ${key}=${value}`;
    }
    lines.push(line);
    for (const child of node.children ?? []) visit(child, depth + 1);
  };
  for (const node of normalize(root)) visit(node, 0);
  return lines.join("\n") + "\n";
}
