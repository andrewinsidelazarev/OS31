// Место каждого элемента страницы, с точностью до сотой точки.
function rects(root) {
    const round = number => Math.round(number * 100) / 100;
    return [...(root || document.body).querySelectorAll('*')].filter(one => !/^(SCRIPT|STYLE|BR|WBR|HEAD|LINK|META|TITLE)$/i.test(one.tagName) && !(one.ownerSVGElement)).map(one => {
        const box = one.getBoundingClientRect();
        const name = one.tagName.toLowerCase() + (one.id ? '#' + one.id : '') + (one.className && one.className.split ? '.' + one.className.split(/\s+/).join('.') : '');
        let path = name;
        for (let up = one.parentElement; up && !path.includes('#'); up = up.parentElement) if (up.id) path = '#' + up.id + ' ' + path;
        return [path, round(box.x + scrollX), round(box.y + scrollY), round(box.width), round(box.height)];
    });
}
function keep(name) {
    return fetch('http://' + location.hostname + ':8737/~keep/' + name + '.json', { method: 'POST', body: JSON.stringify(rects()).replaceAll('],[', '],\n[') });
}
