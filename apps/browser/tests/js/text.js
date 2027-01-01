// Шаблоны, строки, числа и адреса: что выражение даёт и что оно даёт в настоящем браузере.
const names = bad => { try { new RegExp(bad, 'u'); return 'none'; } catch (e) { return e.name; } };
const decode = text => { try { return decodeURIComponent(text); } catch (e) { return e.name; } };
const cases = [
    [() => 'a-b_c/d–e'.match(/[\p{Pd}\p{Pc}/]/gu).join('|'), '-|_|/|–'],
    [() => /^[$\u200c\u200d\p{ID_Continue}]$/u.test('я'), 'true'],
    [() => 'abc где x'.match(/\p{ASCII}+/gu).join('|'), 'abc | x'],
    [() => 'АбвGd'.match(/\p{Lu}/gu).join('|'), 'А|G'],
    [() => 'abc где x ё'.match(/\p{Script=Cyrillic}+/gu).join('|'), 'где|ё'],
    [() => 'abc где ünï Ⅷ'.match(/\p{sc=Latn}+/gu).join('|'), 'abc|ünï|Ⅷ'],
    [() => 'ab12 в'.match(/\P{L}+/gu).join('|'), '12 '],
    [() => '©😀1☀🚀'.match(/\p{Emoji_Presentation}/gu).join('|'), '😀|🚀'],
    [() => '1€ 2$ ₽ +'.match(/\p{Sc}/gu).join('|'), '€|$|₽'],
    [() => '12 ٣٤ x'.match(/\p{gc=Nd}+/gu).join('|'), '12|٣٤'],
    [() => '漢字かな'.match(/\p{Script=Han}+/gu).join('|'), '漢字'],
    [() => ['\\p{Nope}', '\\p{Latin}', '\\p{gc=Nope}', '\\p{'].map(names).join(), 'SyntaxError,SyntaxError,SyntaxError,SyntaxError'],
    [() => /\p{L}/.test('p{L}'), 'true'],
    [() => JSON.stringify(/(?<year>\d{4})-(?<month>\d\d)/.exec('от 2026-12-31').groups), '{"year":"2026","month":"12"}'],
    [() => '2026-12-31'.replace(/(?<y>\d+)-(?<m>\d+)-(?<d>\d+)/, '$<d>.$<m>.$<y>'), '31.12.2026'],
    [() => 'цена 100€ и 200$'.match(/(?<=\D)\d+(?=\$)/g).join(), '200'],
    [() => 'aaa'.replace(/a(?!$)/g, 'b'), 'bba'],
    [() => /(a+)+b/.test('aaaaaaaaaaaaaaaac'), 'false'],
    [() => 'один, два;три'.split(/[,;]\s*/).join('|'), 'один|два|три'],
    [() => 'a1b2'.split(/(\d)/).join('|'), 'a|1|b|2|'],
    [() => [...'x=1;y=2'.matchAll(/(\w)=(\d)/g)].map(m => m[1] + m[2] + m.index).join(), 'x10,y24'],
    [() => { const r = /a/y; r.lastIndex = 1; return [r.test('ba'), r.lastIndex, r.test('ba'), r.lastIndex].join(); }, 'true,2,false,0'],
    [() => 'AbC\nabc'.match(/^abc$/gim).length, '2'],
    [() => /a.c/s.test('a\nc') + ',' + /a.c/.test('a\nc'), 'true,false'],
    [() => /^(?:(\w)(?!\1))+$/.test('abcabc') + ',' + /(\w)\1/.exec('hello')[0], 'true,ll'],
    [() => /ПРИВЕТ/i.test('привет') + ',' + /ſ/i.test('s') + ',' + /ſ/iu.test('s'), 'true,false,true'],
    [() => '😀x'.replace(/./u, '_') + '😀x'.replace(/./, '_').length, '_x3'],
    [() => JSON.stringify(/(a)|(b)/d.exec('xb').indices), '[[1,2],null,[1,2]]'],
    [() => encodeURIComponent("я a/b?😀'") + ' ' + encodeURI('http://x/я?a=b c'), "%D1%8F%20a%2Fb%3F%F0%9F%98%80' http://x/%D1%8F?a=b%20c"],
    [() => decodeURIComponent('%D1%8F%20%F0%9F%98%80') + decodeURI('%2F%D1%8F'), 'я 😀%2Fя'],
    [() => escape('яé a') + unescape('%u044F%E9%20a'), '%u044F%E9%20aяé a'],
    [() => ['%', '%E0%A4%A', '%C0%80'].map(decode).join(), 'URIError,URIError,URIError'],
    [() => [BigInt('0xff') + 1n, BigInt(' 0b101 '), BigInt('0o17'), -7n / 2n, -7n % 2n, 2n ** 100n].join(), '256,5,15,-3,-1,1267650600228229401496703205376'],
    [() => 'ñ'.normalize('NFD').length + ',' + 'и\u0306'.normalize(), '2,й'],
    [() => 'İi'.toLowerCase().length + ',' + 'straße'.toUpperCase(), '3,STRASSE'],
    [() => ['б', 'а', 'я', 'ё', 'е'].sort((a, b) => a.localeCompare(b)).join(''), 'абеёя'],
    [() => 'abc'.at(-1) + 'x'.padStart(3, 'ab') + ' y '.trim() + 'aXbX'.replaceAll('X', '$&$&'), 'cabxyaXXbXX'],
    [() => (1234567.891).toLocaleString('en-US') + ' ' + (0.000001234).toString() + ' ' + (1e21).toString() + ' ' + (255).toString(16) + ' ' + (0.1).toFixed(20), '1,234,567.891 0.000001234 1e+21 ff 0.10000000000000000555'],
];
let bad = 0;
for (const [run, want] of cases) {
    let got;
    try { got = String(run()); } catch (e) { got = String(e); }
    if (got !== want) { ++bad; print(`${run}\n    ${got}\n    want ${want}`); }
}
print(bad ? `${bad} wrong` : 'text is right');
