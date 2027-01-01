// Модули: node и наш движок должны напечатать одно и то же.  node main.js   |   run -m main.js
import first, { count, up, Box as Shape, "odd name" as odd } from "./one.js";
import * as one from "./one.js";
import { again, later, deep, one as same } from "./two.js";
import { even } from "./ring-a.js";
import "./empty.js";
import data from "./late.js";
export { count as counted };
export * from "./two.js";
export default class {}

console.log("order", globalThis.steps.join());
console.log(first(), count, odd);
up();
console.log("live", count, one.count, new Shape(3).size);
console.log(Object.keys(one).join(), Object.prototype.toString.call(one), Object.getPrototypeOf(one), typeof one.nothing);
console.log(again, deep, same === one, later);
console.log(even(10), even(7));
console.log(data, this === undefined, typeof import.meta.url, import.meta === import.meta);
try { count = 5; } catch (error) { console.log(error.name, error.message); }
try { one.count = 5; } catch (error) { console.log(error.name); }
const lazy = await import("./lazy.js");
console.log(lazy.default, lazy.sum(2, 3), (await import("./lazy.js")) === lazy);
for await (const item of [Promise.resolve(1), 2]) console.log("item", item);
await import("./broken.js").catch(error => console.log("import:", error.name));
await import("./broken.js").catch(error => console.log("again:", error.name, error.message));
await import("./missing.js").catch(error => console.log("missing:", error.name));
await import("./thrower.js").catch(error => console.log("thrown:", error.message));
await import("./thrower.js").catch(error => console.log("thrown:", error.message));
const self = await import("./main2.js");
console.log(Object.keys(self).join(), self.default.name, self.f.name, self.g.name, self.x, self.y, self.z);
const from = () => count, nested = { get: () => () => count + first() };
up();
console.log(from(), nested.get()(), typeof count, `${count}`, [count, ...[count]].length, { count }.count);
