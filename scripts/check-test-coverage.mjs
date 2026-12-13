import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const allowed = new Set(["double-covered", "unit-only", "e2e-only", "manual", "planned"]);

function evidenceAnchorPattern(anchor) {
  if (/^[a-z][a-z0-9]*(?:_[a-z0-9]+)*_\*$/.test(anchor)) {
    return new RegExp(`\\b${anchor.slice(0, -1)}\\w+\\b`);
  }
  if (!/^[a-z][a-z0-9]*(?:_[a-z0-9]+)+$/.test(anchor)) return undefined;
  // Bare ticket anchors predate the wildcard syntax and cite their case family.
  const suffix = /^hs2_[a-z0-9]{6}$/.test(anchor) ? "(?:_\\w+)?" : "";
  return new RegExp(`\\b${anchor}${suffix}\\b`);
}

export function validateMatrix(root, text) {
  const match = text.match(/<!-- coverage-matrix:begin -->([\s\S]*?)<!-- coverage-matrix:end -->/);
  const body = match?.[1];
  if (!body) return { count: 0, failures: ["coverage matrix markers are missing"] };
  const rows = body.split("\n").filter((line) => /^\|\s*[a-z0-9][a-z0-9-]*\s*\|/.test(line));
  if (!rows.length) return { count: 0, failures: ["coverage matrix has no feature rows"] };
  const ids = new Set();
  const failures = [];
  const outsideRows = `${text.slice(0, match.index)}${text.slice(match.index + match[0].length)}`
    .split("\n")
    .filter((line) => /^\|\s*[a-z0-9][a-z0-9-]*\s*\|/.test(line));
  for (const row of outsideRows) {
    const id = row.split("|", 3)[1].trim();
    failures.push(`${id}: feature row is outside coverage matrix markers`);
  }

  function references(cell, id, layer) {
    if (cell === "—") return false;
    for (const raw of cell.split(";")) {
      const [ref, anchor = ""] = raw.replaceAll("`", "").split("#", 2).map((part) => part.trim());
      if (layer === "manual" && /^HS2-[A-Z0-9]+$/.test(ref)) continue;
      const file = path.join(root, ref);
      if (!ref || !fs.existsSync(file)) {
        failures.push(`${id}: missing ${layer}${layer === "requirement" ? "" : " evidence"} ${ref}`);
        continue;
      }
      if (layer !== "unit" && layer !== "E2E") continue;
      const pattern = evidenceAnchorPattern(anchor);
      if (pattern && (!fs.statSync(file).isFile() || !pattern.test(fs.readFileSync(file, "utf8")))) {
        failures.push(`${id}: missing ${layer} evidence anchor ${ref}#${anchor}`);
      }
    }
    return true;
  }

  for (const row of rows) {
    const cells = row.split("|").slice(1, -1).map((cell) => cell.trim());
    if (cells.length !== 7) { failures.push(`malformed row: ${row}`); continue; }
    const [id, requirement, , unitCell, e2eCell, manualCell, status] = cells;
    if (ids.has(id)) failures.push(`${id}: duplicate id`); else ids.add(id);
    references(requirement, id, "requirement");
    if (!allowed.has(status)) failures.push(`${id}: invalid status ${status}`);
    const unit = references(unitCell, id, "unit");
    const e2e = references(e2eCell, id, "E2E");
    references(manualCell, id, "manual");
    if (status === "double-covered" && !(unit && e2e)) failures.push(`${id}: double-covered requires unit and E2E evidence`);
    if (status === "unit-only" && !(unit && !e2e)) failures.push(`${id}: unit-only status/evidence disagree`);
    if (status === "e2e-only" && !(!unit && e2e)) failures.push(`${id}: e2e-only status/evidence disagree`);
  }
  return { count: rows.length, failures };
}

if (fileURLToPath(import.meta.url) === path.resolve(process.argv[1])) {
  const root = path.resolve(import.meta.dirname, "..");
  const result = validateMatrix(root, fs.readFileSync(path.join(root, "docs/TEST-COVERAGE.md"), "utf8"));
  if (result.failures.length) {
    console.error(result.failures.join("\n"));
    process.exit(1);
  }
  console.log(`Validated ${result.count} feature coverage rows.`);
}
