// Остановленная функция хранит свои переменные в отдельном месте. Большие строки и массивы лежат в памяти не так, как мелкие, поэтому
// здесь много остановленных функций с большими значениями: после продолжения всё должно быть на месте.
const wait = [];
function* hold(n) {
    const text = String.fromCharCode(65 + n % 26).repeat(3000 + n);
    const list = Array.from({ length: 700 + n }, (_, at) => at * n);
    const small = { n, name: `number ${n}` };
    yield n;
    return text.length === 3000 + n && list.length === 700 + n && list[500] === 500 * n && small.name === `number ${n}`;
}
for (let n = 0; n < 200; n++) {
    const one = hold(n);
    one.next();
    wait.push(one);
}
let lost = wait.filter(one => one.next().value !== true).length;
const later = async n => {
    const text = `${n}`.repeat(3000);
    await null;
    const twin = text + '!';
    await null;
    if (text.length !== `${n}`.length * 3000 || twin.length !== text.length + 1) lost++;
};
Promise.all(Array.from({ length: 200 }, (_, n) => later(n))).then(() => print(lost ? `lost ${lost}` : 'all kept'));
