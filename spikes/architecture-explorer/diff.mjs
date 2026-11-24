import { readFileSync } from 'node:fs';

const [beforePath, afterPath] = process.argv.slice(2);
if (!beforePath || !afterPath) {
  process.stderr.write('Usage: node diff.mjs <before-workspace.json> <after-workspace.json>\n');
  process.exit(2);
}

function graph(path) {
  const workspace = JSON.parse(readFileSync(path, 'utf8'));
  const nodes = new Map();
  const relationships = [];
  const visit = (element, type) => {
    const key = element.properties?.['structurizr.dsl.identifier'];
    if (!key) throw new Error(`Element without a stable DSL identifier: ${element.name}`);
    nodes.set(element.id, { key, label: element.name, type });
    relationships.push(...(element.relationships ?? []));
    for (const child of element.containers ?? []) visit(child, 'container');
    for (const child of element.components ?? []) visit(child, 'component');
  };
  for (const person of workspace.model.people ?? []) visit(person, 'person');
  for (const system of workspace.model.softwareSystems ?? []) visit(system, 'software system');
  for (const element of workspace.model.customElements ?? []) visit(element, element.metadata ?? 'custom');
  const byKey = new Map([...nodes.values()].map((node) => [node.key, node]));
  const edges = new Map();
  for (const relationship of relationships) {
    if (relationship.linkedRelationshipId) continue; // Structurizr-implied context relationship.
    const from = nodes.get(relationship.sourceId)?.key;
    const to = nodes.get(relationship.destinationId)?.key;
    if (!from || !to) throw new Error(`Relationship ${relationship.id} has an unknown endpoint`);
    const key = `${from} -> ${to}: ${relationship.description}`;
    edges.set(key, key);
  }
  return { nodes: byKey, edges };
}

const before = graph(beforePath);
const after = graph(afterPath);
for (const [title, oldSet, newSet, label] of [
  ['Added elements', before.nodes, after.nodes, (node) => `${node.key} (${node.label}; ${node.type})`],
  ['Removed elements', after.nodes, before.nodes, (node) => `${node.key} (${node.label}; ${node.type})`],
  ['Added relationships', before.edges, after.edges, (edge) => edge],
  ['Removed relationships', after.edges, before.edges, (edge) => edge],
]) {
  const added = [...newSet].filter(([key]) => !oldSet.has(key)).map(([, value]) => label(value)).sort();
  process.stdout.write(`${title}: ${added.length}\n`);
  for (const line of added) process.stdout.write(`  ${line}\n`);
}
