import { even } from "./ring-a.js";
(globalThis.steps ??= []).push("ring-b " + even(0));
export function odd(n) { return n === 0 ? false : even(n - 1); }
