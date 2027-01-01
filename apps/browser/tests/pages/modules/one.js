(globalThis.steps ??= []).push("one");
export let count = 1;
export const up = () => { count++; };
export default function () { return "default " + count; }
class Square { constructor(size) { this.size = size * size; } }
const strange = "strange";
export { Square as Box, strange as "odd name" };
export var { a, b: [c, ...d], e = 7 } = { a: 1, b: [2, 3, 4] };
