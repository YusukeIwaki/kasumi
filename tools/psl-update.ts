// Rebuilds the table of public suffixes that kasumi carries
// (crates/kasumi-engine/src/net/public_suffix_list.deflate) from the Public
// Suffix List.
//
//   bun tools/psl-update.ts [url or file] [version]
//
// Without an argument the list is fetched from publicsuffix.org, which is
// where its maintainers ask for it to be fetched from. The copy there says
// which version it is; for a copy that does not (one from the list's
// repository, say), name the version as the second argument. The table
// is the rules of both sections of the list (ICANN and private, as Chromium
// uses them for cookies and for what counts as a site), one per line, in
// ASCII (IDNA names in their xn-- form), sorted bytewise for binary search,
// after a first line that says which version of the list it is. The whole is
// compressed with DEFLATE; kasumi inflates it the first time it is needed.

import { domainToASCII } from "node:url";
import { deflateRawSync, inflateRawSync } from "node:zlib";

const SOURCE = "https://publicsuffix.org/list/public_suffix_list.dat";
const source = process.argv[2] ?? SOURCE;
const text = /^https?:/.test(source) ? await (await fetch(source)).text() : await Bun.file(source).text();

const stated = [/^\/\/ VERSION: (\S+)/m, /^\/\/ COMMIT: (\S+)/m].map((line) => line.exec(text)?.[1]);
const version = process.argv[3] ?? (stated.every(Boolean) ? stated.join(" ") : undefined);
if (version === undefined) throw new Error("the list does not say which version it is: name it as the second argument");

const rules = new Set<string>();
for (const line of text.split("\n")) {
  // A rule ends at the first white space; "//" starts a comment line.
  const rule = line.trim().split(/\s/)[0]!;
  if (rule === "" || rule.startsWith("//")) continue;
  const [, mark, domain] = /^(!|\*\.)?(.*)$/.exec(rule)!;
  const ascii = domainToASCII(domain!);
  if (ascii === "") throw new Error(`cannot convert the rule ${rule}`);
  rules.add(`${mark ?? ""}${ascii}`);
}
if (rules.size < 5000) throw new Error(`only ${rules.size} rules: is this the list?`);

const sorted = [...rules].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
const table = Buffer.from(`${version}\n${sorted.join("\n")}\n`, "ascii");
const packed = deflateRawSync(table, { level: 9 });
if (!inflateRawSync(packed).equals(table)) throw new Error("the table does not survive compression");

await Bun.write(new URL("../crates/kasumi-engine/src/net/public_suffix_list.deflate", import.meta.url), packed);
console.log(`${sorted.length} rules of version ${version}: ${table.length} bytes, ${packed.length} compressed`);
