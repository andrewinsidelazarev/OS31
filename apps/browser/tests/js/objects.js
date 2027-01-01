class A { constructor(x) { this.x = x } get() { return 'A' + this.x } static make() { return 's' } f = 5 }
class B extends A { constructor() { const go = () => super(7); go(); } get() { return (() => 'B' + super.get())() } g = super.get() + 1; static make() { return super.make() + 't' }
  h = (a = super.get()) => a + super.get(); async later() { return super.get() } *gen() { yield super.get() } }
const o = { __proto__: { z() { return 'z' } }, z() { return 'o' + super.z() } };
const b = new B; const out = [b.get(), b.g, b.f, B.make(), b.h(), o.z(), [...b.gen()][0]].join();
if (out !== 'BA7,A71,5,st,A7A7,oz,A7') throw Error(out);
b.later().then(v => { if (v !== 'A7') throw Error(v); print('super ok') });
const big = {}; for (let i = 0; i < 1000; i++) big['k' + i] = i; let s = 0; for (const k in big) s += big[k]; for (let i = 0; i < 1000; i += 2) delete big['k' + i];
if (s !== 499500 || Object.keys(big).length !== 500 || big.k999 !== 999 || big.k998 !== undefined) throw Error('big'); print('big ok');
const mid = {}; for (let i = 0; i < 255; i++) mid['k' + i] = i; for (let i = 0; i < 255; i++) if (mid['k' + i] !== i) throw Error('mid ' + i); mid.k255 = 255; if (mid.k255 !== 255 || mid.k254 !== 254) throw Error('mid'); print('mid ok');
const num = { 1: 'a', 2.5: 'b', 0x10: 'c', 1e3: 'd', 7() { return 'e' }, get 8() { return 'f' } }; class N { 5() { return 5 } 6 = 6; static 9 = 9 }
if ([num[1], num[2.5], num[16], num[1000], num[7](), num[8], new N()[5](), new N()[6], N[9], Object.keys(num).join()].join() !== 'a,b,c,d,e,f,5,6,9,1,7,8,16,1000,2.5') throw Error('num ' + Object.keys(num)); const { 1: one, 16: two } = num; if (one + two !== 'ac') throw Error('pat');
label: { break label } if (1.5e3 !== 1500 || .5 + 1 !== 1.5 || 1_000 !== 1000 || 5..toFixed(1) !== '5.0' || 08 !== 8) throw Error('lit'); print('num ok');
{ class A { constructor(x) { this.x = x } }
class B extends A { constructor() { const go = () => super(7); go(); } }
class C extends A { constructor() { const go = () => super(7); go(); this.y = 1 } }
try { print(new C().x) } catch (e) { print('C ' + e) }
try { print(new B().x) } catch (e) { print('B ' + e) }
}
{ const hidden = Symbol('hidden'), all = []; class Heard { x = 1; set on(run) { (this[hidden] ||= []).push(run) } }
  const give = (one, run) => { one.on = run }; for (let i = 0; i < 5; i++) { const one = new Heard; one.y = 2; give(one, i); all.push(one) }
  if (!all.every((one, i) => Array.isArray(one[hidden]) && one[hidden][0] === i)) throw Error('setter that adds a property'); print('setter ok') }
