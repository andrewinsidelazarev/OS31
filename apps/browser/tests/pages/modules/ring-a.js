import { odd } from "./ring-b.js";
(globalThis.steps ??= []).push("ring-a");
export function even(n) { return n === 0 ? true : odd(n - 1); }
