(globalThis.steps ??= []).push("two");
export * as one from "./one.js";
export { count as again } from "./one.js";
export * from "./three.js";
export let later = "later " + typeof hoisted();
function hoisted() { return 1; }
