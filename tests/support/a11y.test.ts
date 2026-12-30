import { expect, test } from "bun:test";
import { format, fromCdp } from "./a11y";

test("fromCdp hoists the children of ignored nodes", () => {
  const tree = fromCdp([
    {
      nodeId: "1",
      ignored: false,
      role: { value: "RootWebArea" },
      name: { value: "T" },
      childIds: ["2"],
    },
    { nodeId: "2", parentId: "1", ignored: true, childIds: ["3"] },
    {
      nodeId: "3",
      parentId: "2",
      ignored: false,
      role: { value: "button" },
      name: { value: "OK" },
    },
  ]);
  expect(format(tree)).toBe('RootWebArea "T"\n  button "OK"\n');
});

test("format drops line-layout roles and unnamed wrappers, and keeps named ones", () => {
  const text = format({
    role: "RootWebArea",
    children: [
      {
        role: "generic",
        children: [
          { role: "StaticText", name: "a", children: [{ role: "InlineTextBox", name: "a" }] },
        ],
      },
      { role: "generic", name: "named" },
    ],
  });
  expect(text).toBe('RootWebArea\n  StaticText "a"\n  generic "named"\n');
});

test("format prints listed properties and skips false ones", () => {
  const text = format({
    role: "checkbox",
    name: "Agree",
    value: "on",
    properties: { checked: "true", disabled: false, invalid: "false", level: 2, focusable: true },
  });
  expect(text).toBe('checkbox "Agree" value="on" checked level=2\n');
});
