// Команда `with`: имя ищут сначала в объекте, потом в переменных. На ней построены шаблоны страниц у многих старых библиотек.
let withErrors = 0;
const checkWith = (what, got, want) => { if (JSON.stringify(got) !== JSON.stringify(want)) { withErrors++; print('WRONG', what, JSON.stringify(got), 'instead of', JSON.stringify(want)); } };
var outer = 'variable';
(function () {
    var x = 1, y = 2;
    const o = { x: 10, twice() { return this.x * 2; }, nothing: undefined };
    with (o) {
        checkWith('read', [x, y, outer], [10, 2, 'variable']);
        x = 11; y = 3; x += 4; x++;
        checkWith('this', twice(), 32);
        checkWith('typeof', [typeof x, typeof absent, typeof nothing, typeof y], ['number', 'undefined', 'undefined', 'number']);
        var x = 50, fresh = 7;
        let x2 = x;
        checkWith('let', x2, 50);
        checkWith('delete', [delete x, x], [true, 1]);
        x = 5;                                                            // у объекта такого больше нет: это переменная
    }
    checkWith('after', [x, y, o.x, fresh], [5, 3, undefined, 7]);
    // Функция, созданная внутри, помнит объект.
    const list = [];
    for (const one of [{ n: 1 }, { n: 2 }]) with (one) list.push(() => n++, () => n, { get n2() { return n * 2; } });
    list[0](); list[0]();
    checkWith('closures', [list[1](), list[4](), list[2].n2, list[5].n2], [3, 2, 6, 4]);
    // Один в другом, выход из середины, исключение, образцы.
    const inside = () => { for (;;) with ({ a: 1, b: 2 }) with ({ b: 3 }) { if (a + b === 4) return [a, b, y]; break; } };
    checkWith('nested', inside(), [1, 3, 3]);
    let count = 0;
    loop: for (var i = 0; i < 5; i++) with ({ i2: i }) { if (i2 === 3) break loop; if (i2 % 2) continue; count += i2; }
    checkWith('jumps', [count, i], [2, 3]);
    try { with ({ z: 1 }) { throw z; } } catch (e) { checkWith('throw', [e, y], [1, 3]); }
    const to = { p: 0, q: 0 };
    with (to) { [p, { q }] = [5, { q: 6 }]; for (p in { last: 1 }); }
    checkWith('patterns', to, { p: 'last', q: 6 });
    try { with (null) { } checkWith('null', 0, 1); } catch (e) { checkWith('null', e instanceof TypeError, true); }
    try { new Function('"use strict"; with ({}) {}'); checkWith('strict', 0, 1); } catch (e) { checkWith('strict', e instanceof SyntaxError, true); }
    with ([1, 2]) checkWith('unscopables', [length, typeof keys, typeof join], [2, 'undefined', 'function']);
})();
// Так делают шаблоны: программа из строки, объект за ней — посредник, который сам решает, какие имена его.
const render = new Function('Lib', 'return function render(it, own) { with (it) { const { up: _up } = Lib; return own + _up(name) + items.map(i => i + tail).join("") + Math.max(1, 2) } }')({ up: text => text.toUpperCase() });
const seen = [];
const it = new Proxy({ name: 'vue', items: [1, 2], tail: ';' }, { has(target, key) { seen.push(key); return key in target; } });
checkWith('template', render(it, '>'), '>VUE1;2;2');
checkWith('asked', seen.includes('Math') && !seen.includes('own2'), true);
checkWith('generator', [...(function* () { with ({ g: 1 }) { yield g; g = 2; yield g; } })()], [1, 2]);
var k = 'global'; with ({ k: 'object' }) { var k = 'changed'; function made() { return k; } }
checkWith('top', [k, made()], ['global', 'changed']);
print(withErrors ? `${withErrors} wrong` : 'with is right');
