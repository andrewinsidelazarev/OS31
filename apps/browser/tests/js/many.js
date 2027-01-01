// Много параметров сразу и глубокая рекурсия: таблица регистров небольшая, а длинные списки идут мимо неё.
let wrong = 0;
const same = (name, got, want) => { if (got !== want) { ++wrong; print('WRONG', name, got, 'instead of', want); } };
const bytes = Array.from({ length: 0x8000 }, (_, index) => 65 + index % 26);
same('fromCharCode.apply', String.fromCharCode.apply(null, bytes).length, 0x8000);
same('fromCharCode spread', String.fromCharCode(...bytes).slice(-3), String.fromCharCode(bytes.at(-3), bytes.at(-2), bytes.at(-1)));
same('typed apply', String.fromCharCode.apply(null, new Uint8Array(bytes)).charCodeAt(700), bytes[700]);
same('Math.max', Math.max(...bytes.map((byte, index) => index)), 0x7fff);
const list = [];
same('push', list.push(...bytes), 0x8000);
same('push last', list[0x7fff], bytes[0x7fff]);
same('concat', [].concat(...bytes.map(one => [one, one])).length, 0x10000);
same('new Array', new Array(...bytes).length, 0x8000);
same('Reflect.construct', Reflect.construct(Array, bytes).length, 0x8000);
same('Array.of', Array.of(...bytes)[5], 70);
let threw = '';
try { new Math.max(...bytes); } catch (error) { threw = error.name; }
same('not a constructor', threw, 'TypeError');
function count() { return arguments.length; }
same('own function', count(...bytes.slice(0, 5000)), 5000);
class Many extends Array { constructor(...items) { super(...items); } }
same('super', new Many(...bytes.slice(0, 3000)).length, 3000);
const objects = Array.from({ length: 2000 }, (_, index) => ({ index }));
same('objects', [].concat(...objects.map(one => [{ index: one.index }]))[1999].index, 1999);
const depth = level => level ? 1 + depth(level - 1) : 0;
same('recursion', depth(1200), 1200);
let error = '';
try { (function again() { again(); again(); })(); } catch (caught) { error = caught.name; }
same('endless recursion', error, 'RangeError');
print(wrong ? `${wrong} wrong` : 'all right');
