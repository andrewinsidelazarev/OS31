// Функции браузера, которые удобнее написать на самом JavaScript: события, запросы, история, наблюдатели.
// `$` — действия, которые умеет только сама программа браузера; описаны в bind/window.rs. Страницам `$` не виден.
// Функция переводится в команды при первом вызове, поэтому то, чем страница не пользуется, почти ничего не стоит.
(function ($, window) {
'use strict';
// Страница вправе подменить встроенное, поэтому нужное запоминаем сразу.
const { Object, Array, Promise, Map, Set, WeakMap, Error, TypeError, Reflect, JSON, Math, Uint8Array, ArrayBuffer, Function, String, Date } = window;
const { setTimeout, clearTimeout } = $;
const then = Promise.prototype.then;
const when = (promise, good, bad) => Reflect.apply(then, promise, [good, bad]);
const { define, hide } = $;
const document = $.document;
// Внутреннее состояние объектов: чужому символу взяться неоткуда.
const S = Symbol('state'), LIST = Symbol('listeners'), STOP = Symbol('stop'), PATH = Symbol('path'), QUIET = Symbol('passive');
const own = (object, more) => Object.defineProperties(object, Object.getOwnPropertyDescriptors(more));
// Сделать класс видимым странице.
const show = (...classes) => classes.forEach(one => $.expose(one.name, one));
// Числа с именами: `Range.START_TO_START`, `Event.AT_TARGET`. Есть и у самого класса, и у каждого его объекта.
const constants = (Kind, names, from = 0) => names.split(' ').forEach((name, at) => { for (const place of [Kind, Kind.prototype]) Object.defineProperty(place, name, { value: at + from, enumerable: true }); });
// Виды объектов, которых странице самой не создать: она только узнаёт их (`x instanceof ValidityState`) и дополняет.
const kind = (name, more, up) => {
    const refuse = () => { throw new TypeError('Illegal constructor'); };
    const Kind = up ? { [name]: class extends up { constructor() { super(refuse()); } } }[name] : { [name]: class { constructor() { refuse(); } } }[name];
    if (typeof more === 'string') for (const field of more.split(' ')) Object.defineProperty(Kind.prototype, field, { get() { return this[S][field]; }, enumerable: true, configurable: true });
    else if (more) own(Kind.prototype, more);
    $.expose(name, Kind);
    return Kind;
};
const like = (Kind, values) => { const one = Object.create(Kind.prototype); hide(one, S, values); return one; };
const extend = (name, more) => { own(window[name].prototype, more); $.expose(null, window[name]); };

class DOMException extends Error {
    constructor(message = '', name = 'Error') {
        super(message);
        hide(this, 'name', typeof name === 'object' ? name.name || 'Error' : `${name}`);
    }
    get code() {
        const names = ['', 'IndexSizeError', '', 'HierarchyRequestError', 'WrongDocumentError', 'InvalidCharacterError', '', 'NoModificationAllowedError', 'NotFoundError', 'NotSupportedError', 'InUseAttributeError',
            'InvalidStateError', 'SyntaxError', 'InvalidModificationError', 'NamespaceError', 'InvalidAccessError', '', 'TypeMismatchError', 'SecurityError', 'NetworkError', 'AbortError', 'URLMismatchError',
            'QuotaExceededError', 'TimeoutError', 'InvalidNodeTypeError', 'DataCloneError'];
        return Math.max(0, names.indexOf(this.name));
    }
}
show(DOMException);

// ───────── События ─────────

// Обработчики страницы хранятся у самого объекта: список записей { type, callback, capture, once, passive, gone, handler }.
const listenersOf = target => target[LIST] || hide(target, LIST, []);
function forget(target, one) {
    one.gone = true;
    const list = target[LIST], at = list.indexOf(one);
    if (at >= 0) list.splice(at, 1);
}
const optionsOf = options => (typeof options === 'object' && options !== null) || typeof options === 'function' ? options : { capture: !!options };
extend('EventTarget', {
    addEventListener(type, callback, options) {
        const target = this ?? window;
        if (callback == null) return;
        const { capture, once, passive, signal } = optionsOf(options);
        type = `${type}`;
        if (signal && signal.aborted) return;
        const list = listenersOf(target);
        for (const one of list) if (one.type === type && one.callback === callback && one.capture === !!capture && !one.handler) return;
        const one = { type, callback, capture: !!capture, once: !!once, passive: !!passive, gone: false, handler: false };
        list.push(one);
        $.heard(type);
        if (signal) signal.addEventListener('abort', () => forget(target, one), { once: true });
    },
    removeEventListener(type, callback, options) {
        const target = this ?? window, list = target[LIST];
        if (!list) return;
        const capture = !!optionsOf(options).capture;
        const one = list.find(one => one.type === `${type}` && one.callback === callback && one.capture === capture && !one.handler);
        if (one) forget(target, one);
    },
    dispatchEvent(event) {
        if (!(event instanceof Event)) throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.");
        if (event.eventPhase) throw new DOMException('The event is already being dispatched.', 'InvalidStateError');
        event.isTrusted = false;
        return dispatch(this ?? window, event);
    },
});
class Event {
    constructor(type, init) {
        if (!arguments.length) throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.");
        this.type = `${type}`;
        this.bubbles = !!(init && init.bubbles);
        this.cancelable = !!(init && init.cancelable);
        this.composed = !!(init && init.composed);
        this.target = null;
        this.currentTarget = null;
        this.eventPhase = 0;
        this.defaultPrevented = false;
        this.isTrusted = false;
        this.timeStamp = $.now();
        hide(this, STOP, 0);
    }
    preventDefault() { if (this.cancelable && !this[QUIET]) this.defaultPrevented = true; }
    stopPropagation() { this[STOP] ||= 1; }
    stopImmediatePropagation() { this[STOP] = 2; }
    composedPath() { return this[PATH] ? this[PATH].slice() : []; }
    initEvent(type, bubbles, cancelable) { this.type = `${type}`; this.bubbles = !!bubbles; this.cancelable = !!cancelable; }
    get srcElement() { return this.target; }
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(value) { if (!value) this.preventDefault(); }
    get cancelBubble() { return !!this[STOP]; }
    set cancelBubble(value) { if (value) this.stopPropagation(); }
}
['NONE', 'CAPTURING_PHASE', 'AT_TARGET', 'BUBBLING_PHASE'].forEach((name, number) => { Event[name] = Event.prototype[name] = number; });
show(Event);
// Остальные виды событий отличаются от общего только набором свойств.
const keys = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
const kinds = {
    UIEvent: ['Event', { view: null, detail: 0 }],
    MouseEvent: ['UIEvent', { screenX: 0, screenY: 0, clientX: 0, clientY: 0, movementX: 0, movementY: 0, button: 0, buttons: 0, relatedTarget: null, ...keys }],
    PointerEvent: ['MouseEvent', { pointerId: 1, width: 1, height: 1, pressure: 0, tiltX: 0, tiltY: 0, twist: 0, pointerType: '', isPrimary: false }],
    WheelEvent: ['MouseEvent', { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 }],
    DragEvent: ['MouseEvent', { dataTransfer: null }],
    KeyboardEvent: ['UIEvent', { key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0, which: 0, ...keys }],
    TouchEvent: ['UIEvent', { touches: [], targetTouches: [], changedTouches: [], ...keys }],
    FocusEvent: ['UIEvent', { relatedTarget: null }],
    InputEvent: ['UIEvent', { data: null, inputType: '', isComposing: false, dataTransfer: null }],
    CompositionEvent: ['UIEvent', { data: '' }],
    CustomEvent: ['Event', { detail: null }],
    ProgressEvent: ['Event', { lengthComputable: false, loaded: 0, total: 0 }],
    MessageEvent: ['Event', { data: null, origin: '', lastEventId: '', source: null, ports: [] }],
    ErrorEvent: ['Event', { message: '', filename: '', lineno: 0, colno: 0, error: null }],
    PromiseRejectionEvent: ['Event', { promise: null, reason: undefined }],
    HashChangeEvent: ['Event', { oldURL: '', newURL: '' }],
    PopStateEvent: ['Event', { state: null }],
    PageTransitionEvent: ['Event', { persisted: false }],
    StorageEvent: ['Event', { key: null, oldValue: null, newValue: null, url: '', storageArea: null }],
    TransitionEvent: ['Event', { propertyName: '', elapsedTime: 0, pseudoElement: '' }],
    AnimationEvent: ['Event', { animationName: '', elapsedTime: 0, pseudoElement: '' }],
    SubmitEvent: ['Event', { submitter: null }],
    FormDataEvent: ['Event', { formData: null }],
    ToggleEvent: ['Event', { oldState: '', newState: '' }],
    ClipboardEvent: ['Event', { clipboardData: null }],
    CloseEvent: ['Event', { code: 0, reason: '', wasClean: false }],
    MediaQueryListEvent: ['Event', { matches: false, media: '' }],
    BeforeUnloadEvent: ['Event', {}],
};
for (const name in kinds) {
    const [up, fields] = kinds[name], Up = window[up];
    $.expose(name, { [name]: class extends Up {
        constructor(type, init) {
            super(type, init);
            for (const field in fields) this[field] = init && init[field] !== undefined ? init[field] : fields[field];
        }
    } }[name]);
}
const { MouseEvent, PointerEvent, KeyboardEvent, FocusEvent, InputEvent, ErrorEvent, ProgressEvent, MessageEvent } = window;
extend('MouseEvent', {
    get x() { return this.clientX; },
    get y() { return this.clientY; },
    get pageX() { return this.clientX + $.view(2); },
    get pageY() { return this.clientY + $.view(3); },
    get layerX() { return this.pageX; },
    get layerY() { return this.pageY; },
    get offsetX() { const rect = $.rect(this.target); return rect ? this.clientX - rect[0] : this.clientX; },
    get offsetY() { const rect = $.rect(this.target); return rect ? this.clientY - rect[1] : this.clientY; },
    get which() { return this.button + 1; },
    getModifierState(name) { return !!this[{ Control: 'ctrlKey', Shift: 'shiftKey', Alt: 'altKey', Meta: 'metaKey' }[name]]; },
    initMouseEvent(type, bubbles, cancelable, view, detail, screenX, screenY, clientX, clientY, ctrlKey, altKey, shiftKey, metaKey, button, relatedTarget) {
        this.initEvent(type, bubbles, cancelable);
        Object.assign(this, { view, detail, screenX, screenY, clientX, clientY, ctrlKey, altKey, shiftKey, metaKey, button, relatedTarget });
    },
});
extend('KeyboardEvent', { getModifierState: MouseEvent.prototype.getModifierState });
extend('CustomEvent', { initCustomEvent(type, bubbles, cancelable, detail) { this.initEvent(type, bubbles, cancelable); this.detail = detail; } });

// Событие браузера, а не программы.
function make(Kind, type, init) {
    const event = new Kind(type, init);
    event.isTrusted = true;
    return event;
}
function report(error) {
    const text = $.report(error);
    const event = make(ErrorEvent, 'error', { cancelable: true, message: `Uncaught ${text[0]}`, filename: text[1], lineno: text[2], colno: text[3], error });
    if (dispatch(window, event)) $.log('error', `Uncaught ${text[4]}`);
}
// Обработчик из атрибута: <button onclick="…">.
function inline(node, type) {
    if (typeof node.getAttribute !== 'function') return null;
    const code = node.getAttribute('on' + type);
    if (code === null) return null;
    const made = node[S] || hide(node, S, {});
    if (made['on' + type]?.code !== code) {
        let run = null;
        try { run = new Function('event', code); } catch (error) { report(error); }
        made['on' + type] = { code, run };
    }
    return made['on' + type].run;
}
const ofWindow = new Set(['load', 'unload', 'beforeunload', 'hashchange', 'popstate', 'resize', 'message', 'storage', 'online', 'offline', 'pageshow', 'pagehide', 'error', 'scroll', 'blur', 'focus']);
function call(node, event, run, handler) {
    try {
        const result = typeof run === 'function' ? Reflect.apply(run, node, handler && event.type === 'error' && event instanceof ErrorEvent ? [event.message, event.filename, event.lineno, event.colno, event.error] : [event]) : run.handleEvent(event);
        if (handler && (event.type === 'error' && event instanceof ErrorEvent ? result === true : result === false)) event.preventDefault();
    } catch (error) {
        if (event.type === 'error') $.log('error', $.report(error)[4]); else report(error);
    }
    // Между обработчиками события пользователя исполняются обещания.
    if (event.isTrusted) $.rest();
}
function invoke(node, event, phase, capture) {
    event.currentTarget = node;
    event.eventPhase = phase;
    const list = node[LIST];
    if (list && list.length) {
        for (const one of list.slice()) {
            if (one.type !== event.type || one.capture !== capture || one.gone) continue;
            if (one.once) forget(node, one);
            event[QUIET] = one.passive;
            call(node, event, one.callback, one.handler);
            if (event[STOP] === 2) return;
        }
        event[QUIET] = false;
    }
    if (capture) return;
    const from = node === window ? ofWindow.has(event.type) && document.body : node;
    if (from && !(from === document.body && node !== window && ofWindow.has(event.type))) {
        const run = inline(from, event.type);
        if (run) call(node, event, run, true);
    }
}
function pathOf(target, event) {
    const path = [target];
    if ($.isNode(target)) {
        for (let at = target; ;) {
            const up = at.parentNode || (event.composed && at.host) || (at.nodeType === 11 && at.host && at !== target ? at.host : null);
            if (!up) break;
            path.push(at = up);
        }
        if (path[path.length - 1] === document && event.type !== 'load') path.push(window);
    }
    return path;
}
function dispatch(target, event) {
    const path = pathOf(target, event), size = path.length;
    hide(event, PATH, path);
    event.target = target;
    // Кто снаружи внутреннего дерева, тот видит вместо цели её хозяина.
    const seen = path.map(() => target);
    for (let at = 1, now = target; at < size; at++) {
        if (path[at - 1].nodeType === 11 && path[at - 1].host === path[at]) now = path[at];
        seen[at] = now;
    }
    const click = event.type === 'click' && event instanceof MouseEvent;
    const active = click ? path.find(node => node !== window && node.nodeType === 1 && activates(node)) : null;
    const undo = active ? before(active) : null;
    const outer = window.event;
    window.event = event;
    for (let at = size - 1; at >= 0 && !event[STOP]; at--) {
        event.target = seen[at];
        invoke(path[at], event, seen[at] === path[at] ? 2 : 1, true);
    }
    for (let at = 0; at < size && !event[STOP]; at++) {
        if (at && !event.bubbles && seen[at] !== path[at]) continue;
        event.target = seen[at];
        invoke(path[at], event, seen[at] === path[at] ? 2 : 3, false);
    }
    window.event = outer;
    event.eventPhase = 0;
    event.currentTarget = null;
    event.target = seen[size - 1];
    event[PATH] = null;
    event[STOP] = 0;
    if (active) {
        if (event.defaultPrevented) undo?.(); else act(active, event);
    }
    return !event.defaultPrevented;
}
const fire = (target, type, init, Kind = Event) => dispatch(target, make(Kind, type, init));

// Свойства onclick, onload и другие: они есть у окна, документа и элементов.
const handlers = ('abort animationcancel animationend animationiteration animationstart auxclick beforeinput blur cancel canplay canplaythrough change click close contextmenu copy cuechange cut dblclick drag dragend ' +
    'dragenter dragleave dragover dragstart drop durationchange emptied ended error focus formdata gotpointercapture input invalid keydown keypress keyup load loadeddata loadedmetadata loadstart lostpointercapture ' +
    'mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup progress ratechange ' +
    'reset resize scroll scrollend securitypolicyviolation seeked seeking select selectionchange selectstart slotchange stalled submit suspend timeupdate toggle ' +
    'transitioncancel transitionend transitionrun transitionstart volumechange waiting wheel').split(' ');
const more = { window: 'afterprint beforeprint beforeunload hashchange languagechange message messageerror offline online pagehide pageshow popstate rejectionhandled storage unhandledrejection unload'.split(' '), document: ['readystatechange', 'visibilitychange', 'fullscreenchange'] };
const accessors = {};
function handler(type) {
    return accessors[type] ||= {
        get() {
            const target = this ?? window;
            return (target[LIST] && target[LIST].find(one => one.handler && one.type === type)?.callback) || inline(target, type);
        },
        set(run) {
            const target = this ?? window, list = listenersOf(target), old = list.find(one => one.handler && one.type === type);
            if (typeof run !== 'function' && (typeof run !== 'object' || run === null)) { if (old) forget(target, old); return; }
            if (old) { old.callback = run; return; }
            list.push({ type, callback: run, capture: false, once: false, passive: false, gone: false, handler: true });
            $.heard(type);
        },
        enumerable: true, configurable: true,
    };
}
const listen = (object, names) => names.forEach(type => Object.defineProperty(object, 'on' + type, handler(type)));
class Window extends EventTarget { constructor() { throw new TypeError('Illegal constructor'); } }
listen(Window.prototype, handlers.concat(more.window));
listen(window.Document.prototype, handlers.concat(more.document));
listen(window.HTMLElement.prototype, handlers);
listen(window.SVGElement.prototype, handlers);
show(Window);
Object.setPrototypeOf(window, Window.prototype);

// ───────── Что происходит от нажатия ─────────

// Открытые всплывающие окна по порядку. Окно вида «auto» закрывается, когда открыли другое, нажали мимо или на Escape; то, внутри чего
// стоит `keep`, остаётся.
const popovers = [];
function closePopovers(keep) { for (const one of [...popovers].reverse()) if (one.popover === 'auto' && !(keep && one.contains(keep))) one.hidePopover(); }
// Что кнопка велит другому элементу: `popovertarget`, `commandfor`.
function obey(node) {
    const of = name => node.getRootNode().getElementById(node.getAttribute(name) ?? ''), box = of('popovertarget'), other = of('commandfor');
    if (box && box.popover !== null) { const what = node.getAttribute('popovertargetaction'); box.togglePopover(what === 'show' ? true : what === 'hide' ? false : undefined); return true; }
    if (!other) return false;
    const command = node.getAttribute('command')?.toLowerCase() ?? '';
    const event = make(Event, 'command', { cancelable: true });
    Object.assign(event, { command, source: node });
    if (!dispatch(other, event)) return true;
    if (command === 'show-modal') other.open || other.showModal?.();
    else if (command === 'close') other.close?.(node.value || undefined);
    else if (command === 'request-close') other.requestClose?.(node.value || undefined);
    else if (/^(show|hide|toggle)-popover$/.test(command)) other.togglePopover(command[0] === 's' ? true : command[0] === 'h' ? false : undefined);
    return true;
}
const buttonType = node => node.localName === 'button' ? node.type : node.localName === 'input' ? node.type : '';
function activates(node) {
    switch (node.localName) {
        case 'a': case 'area': return node.hasAttribute('href') || node.hasAttribute('xlink:href');
        case 'button': case 'label': case 'summary': return true;
        case 'iframe': case 'frame': return node.hasAttribute('src');
        case 'input': return ['submit', 'image', 'reset', 'checkbox', 'radio', 'button'].includes(node.type);
    }
    return false;
}
// Галочка меняется до события; отменили событие — вернётся обратно.
function before(node) {
    if (node.localName !== 'input' || node.disabled) return null;
    if (node.type === 'checkbox') {
        const { checked, indeterminate } = node;
        node.indeterminate = false;
        node.checked = !checked;
        return () => { node.checked = checked; node.indeterminate = indeterminate; };
    }
    if (node.type === 'radio') {
        const root = node.getRootNode(), form = node.form;
        const old = [...root.querySelectorAll('input[type=radio]')].find(one => one.checked && one.name === node.name && one.form === form);
        node.checked = true;
        return () => { if (old) old.checked = true; else node.checked = false; };
    }
    return null;
}
function act(node, event) {
    switch (node.localName) {
        case 'a': case 'area': {
            const url = $.url(node.getAttribute('href') ?? node.getAttribute('xlink:href'), document.baseURI);
            if (!url) return;
            if (url[1] === 'javascript:') {
                try { (0, window.eval)($.unescape(url[0].slice(11))); } catch (error) { report(error); }
                return;
            }
            return $.go(url[0], false, node.getAttribute('target') || '', node.hasAttribute('download') || event.ctrlKey);
        }
        // Страницу внутри страницы браузер не показывает, но открыть её саму по себе можно.
        case 'iframe': case 'frame': {
            const url = $.url(node.getAttribute('src'), document.baseURI);
            return url && /^https?:$/.test(url[1]) ? $.go(url[0], false, '', event.ctrlKey) : undefined;
        }
        case 'summary': {
            const box = node.parentNode;
            if (box?.localName === 'details') box.open = !box.open;
            return;
        }
        case 'label': {
            const field = node.control;
            if (field && event.target !== field && !field.contains(event.target) && !event.target.closest?.('a[href],button,input,select,textarea')) {
                field.focus();
                field.click();
            }
            return;
        }
    }
    if (node.disabled || buttonType(node) && !(node.form && buttonType(node) === 'submit') && obey(node)) return;
    switch (buttonType(node)) {
        case 'submit': case 'image': return node.form && submit(node.form, node);
        case 'reset': return node.form && node.form.reset();
        case 'checkbox': case 'radio':
            if (node.isConnected) {
                fire(node, 'input', { bubbles: true, composed: true });
                fire(node, 'change', { bubbles: true });
            }
    }
}
extend('HTMLElement', {
    click() {
        if (this.disabled) return;
        dispatch(this, new PointerEvent('click', { bubbles: true, cancelable: true, composed: true, view: window }));
    },
    focus(options) { if ($.canFocus(this)) focusOn(this, options); },
    blur() { if ($.focused() === this) focusOn(null); },
    attachInternals() { return { setFormValue() {}, setValidity() {}, states: new Set(), form: null, shadowRoot: this.shadowRoot }; },
    get popover() { const kind = this.getAttribute('popover')?.toLowerCase(); return kind === undefined ? null : kind === '' || kind === 'auto' ? 'auto' : kind === 'hint' ? 'hint' : 'manual'; },
    set popover(value) { if (value === null || value === undefined) this.removeAttribute('popover'); else this.setAttribute('popover', value); },
    showPopover() {
        if (this.popover === null || !this.isConnected) throw new DOMException("Failed to execute 'showPopover' on 'HTMLElement': Not supported on element that does not have a valid value for the 'popover' attribute.", 'NotSupportedError');
        if ($.raise(this) || !fire(this, 'beforetoggle', { cancelable: true, oldState: 'closed', newState: 'open' }, window.ToggleEvent)) return;
        if (this.popover === 'auto') closePopovers(this);
        $.raise(this, true);
        popovers.push(this);
        $.task(() => fire(this, 'toggle', { oldState: 'closed', newState: 'open' }, window.ToggleEvent));
        (this.autofocus ? this : this.querySelector('[autofocus]'))?.focus();
    },
    hidePopover() {
        if (this.popover === null) throw new DOMException("Failed to execute 'hidePopover' on 'HTMLElement': Not supported on element that does not have a valid value for the 'popover' attribute.", 'NotSupportedError');
        if (!popovers.includes(this)) return;
        fire(this, 'beforetoggle', { oldState: 'open', newState: 'closed' }, window.ToggleEvent);
        popovers.splice(popovers.indexOf(this), 1);
        $.raise(this, false);
        $.task(() => fire(this, 'toggle', { oldState: 'open', newState: 'closed' }, window.ToggleEvent));
    },
    togglePopover(force) { const open = popovers.includes(this), want = typeof force === 'object' ? !open : force ?? !open; if (want !== open) want ? this.showPopover() : this.hidePopover(); return want; },
    get draggable() { const value = this.getAttribute('draggable'); return value === 'true' || value !== 'false' && (this.localName === 'img' || this.localName === 'a' && this.hasAttribute('href')); },
    set draggable(value) { this.setAttribute('draggable', !!value); },
    get spellcheck() { return this.closest('[spellcheck]')?.getAttribute('spellcheck') !== 'false'; }, set spellcheck(value) { this.setAttribute('spellcheck', !!value); },
    get translate() { return this.closest('[translate]')?.getAttribute('translate') !== 'no'; }, set translate(value) { this.setAttribute('translate', value ? 'yes' : 'no'); },
    get autocapitalize() { return this.getAttribute('autocapitalize') ?? ''; }, set autocapitalize(value) { this.setAttribute('autocapitalize', value); },
});
extend('SVGElement', { focus: window.HTMLElement.prototype.focus, blur: window.HTMLElement.prototype.blur });
let atFocus = '';
function focusOn(node, options) {
    const old = $.focused();
    if (old === node) return;
    if (old && 'value' in old && old.value !== atFocus && ['input', 'textarea'].includes(old.localName)) fire(old, 'change', { bubbles: true });
    $.setFocus(node, !!options?.focusVisible);
    if (old) {
        fire(old, 'blur', { relatedTarget: node, composed: true }, FocusEvent);
        fire(old, 'focusout', { bubbles: true, relatedTarget: node, composed: true }, FocusEvent);
    }
    if (!node || $.focused() !== node) return;
    atFocus = 'value' in node ? node.value : '';
    if (!options?.preventScroll) node.scrollIntoView({ block: 'nearest' });
    fire(node, 'focus', { relatedTarget: old, composed: true }, FocusEvent);
    fire(node, 'focusin', { bubbles: true, relatedTarget: old, composed: true }, FocusEvent);
}

// ───────── Формы ─────────

const ValidityState = kind('ValidityState', 'valueMissing typeMismatch patternMismatch tooLong tooShort rangeUnderflow rangeOverflow stepMismatch badInput customError valid');
function validity(field) {
    const value = field.value ?? '', type = field.type, state = field[S]?.custom || '';
    const result = {
        customError: !!state,
        valueMissing: !!field.required && (type === 'checkbox' ? !field.checked : type === 'radio' ? ![...(field.form || field.getRootNode()).querySelectorAll('input[type=radio]')].some(one => one.name === field.name && one.checked) : value === ''),
        typeMismatch: value !== '' && (type === 'email' ? !/^[^\s@]+@[^\s@]+$/.test(value) : type === 'url' && !$.url(value, null)),
        patternMismatch: false, tooLong: false, rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false,
        tooShort: value !== '' && field.minLength > 0 && value.length < field.minLength && field[S]?.typed === true,
    };
    const pattern = field.getAttribute('pattern');
    if (pattern && value !== '') try { result.patternMismatch = !new RegExp(`^(?:${pattern})$`, 'u').test(value); } catch { /* непонятный образец не мешает */ }
    if ((type === 'number' || type === 'range') && value !== '') {
        const min = parseFloat(field.min), max = parseFloat(field.max);
        result.rangeUnderflow = +value < min;
        result.rangeOverflow = +value > max;
    }
    result.valid = !Object.values(result).includes(true);
    return like(ValidityState, result);
}
const checks = {
    get validity() { return validity(this); },
    get willValidate() { return !this.disabled && !this.readOnly; },
    get validationMessage() { return this[S]?.custom || (validity(this).valid ? '' : 'Please fill in this field correctly.'); },
    setCustomValidity(text) { (this[S] || hide(this, S, {})).custom = `${text}`; },
    checkValidity() { return !this.willValidate || validity(this).valid || (fire(this, 'invalid', { cancelable: true }), false); },
    reportValidity() { const good = this.checkValidity(); if (!good) this.focus(); return good; },
};
['HTMLInputElement', 'HTMLTextAreaElement', 'HTMLSelectElement', 'HTMLButtonElement'].forEach(name => extend(name, checks));
extend('HTMLInputElement', {
    get files() { return this.type === 'file' ? [] : null; },
    get valueAsNumber() { return this.value === '' ? NaN : +this.value; },
    set valueAsNumber(number) { this.value = `${number}`; },
    get valueAsDate() { const date = new Date(this.value); return isNaN(date) ? null : date; },
    get list() { const id = this.getAttribute('list'); return id ? this.getRootNode().getElementById(id) : null; },
    stepUp(count = 1) { this.value = `${(+this.value || 0) + count * (+this.step || 1)}`; },
    stepDown(count = 1) { this.stepUp(-count); },
    showPicker() {},
    setRangeText(text, from = this.selectionStart, to = this.selectionEnd) { this.value = this.value.slice(0, from) + text + this.value.slice(to); },
});
const formOf = node => { const id = node.getAttribute('form'); return id ? node.getRootNode().getElementById(id) : node.closest('form'); };
for (const name of ['HTMLButtonElement', 'HTMLFieldSetElement', 'HTMLOutputElement', 'HTMLObjectElement', 'HTMLLegendElement']) extend(name, { get form() { return formOf(this); } });
extend('HTMLButtonElement', { get labels() { return document.querySelectorAll(`label[for="${this.id}"]`); } });
extend('HTMLLabelElement', {
    get control() {
        const id = this.getAttribute('for');
        return id !== null ? this.getRootNode().getElementById?.(id) ?? null : this.querySelector('input:not([type=hidden]),select,textarea,button,output,meter,progress');
    },
    get form() { return this.control?.form ?? null; },
});
extend('HTMLFormElement', {
    submit() { send(this, null); },
    requestSubmit(button) { submit(this, button || null); },
    reset() {
        if (!fire(this, 'reset', { bubbles: true, cancelable: true })) return;
        for (const field of this.elements) $.resetField(field);
    },
    checkValidity() { return [...this.elements].filter(field => field.checkValidity && !field.checkValidity()).length === 0; },
    reportValidity() { const bad = [...this.elements].find(field => field.checkValidity && !field.checkValidity()); bad?.focus(); return !bad; },
    get action() { return $.url(this.getAttribute('action') || $.address(), document.baseURI)?.[0] ?? ''; },
    set action(value) { this.setAttribute('action', value); },
    get encoding() { return this.enctype; },
});
function submit(form, button) {
    if (!form.noValidate && !button?.hasAttribute('formnovalidate') && !form.reportValidity()) return;
    if (dispatch(form, make(window.SubmitEvent, 'submit', { bubbles: true, cancelable: true, submitter: button }))) {
        // `method=dialog`: форма никуда не уходит, а закрывает своё окно; ответ — значение нажатой кнопки.
        if ((button?.getAttribute('formmethod') ?? form.getAttribute('method') ?? '').toLowerCase() === 'dialog') form.closest('dialog')?.close(button?.getAttribute('value') ?? undefined);
        else send(form, button);
    }
}
// Отправить форму обычным способом: открыть новую страницу.
function send(form, button) {
    const data = new FormData(form, button);
    const method = (button?.getAttribute('formmethod') || form.getAttribute('method') || 'get').toLowerCase();
    const type = (button?.getAttribute('formenctype') || form.enctype).toLowerCase();
    const url = $.url(button?.getAttribute('formaction') || form.getAttribute('action') || $.address(), document.baseURI);
    if (!url || method === 'dialog') return;
    if (method !== 'post') return $.go($.urlSet(url[0], 'search', new URLSearchParams(data).toString())[0], false, form.target, false);
    const body = type === 'multipart/form-data' ? bodyOf(data) : [$.encode(new URLSearchParams(data).toString()), 'application/x-www-form-urlencoded'];
    $.go(url[0], false, form.target, false, body[0], body[1]);
}
class FormData {
    constructor(form, button) {
        hide(this, S, []);
        if (!form) return;
        for (const field of form.elements) {
            const { name, type, localName } = field;
            if (!name || field.disabled || field.closest('fieldset[disabled],datalist')) continue;
            if (localName === 'select') { for (const option of field.selectedOptions) if (!option.disabled) this.append(name, option.value); }
            else if (type === 'checkbox' || type === 'radio') { if (field.checked) this.append(name, field.hasAttribute('value') ? field.value : 'on'); }
            else if (type === 'file') this.append(name, new File([], ''));
            else if (type === 'image') { if (field === button) { this.append(`${name}.x`, '0'); this.append(`${name}.y`, '0'); } }
            else if (localName === 'button' || ['submit', 'reset', 'button'].includes(type)) { if (field === button) this.append(name, field.value); }
            else if (localName === 'input' || localName === 'textarea') this.append(name, localName === 'textarea' ? field.value.replace(/\r?\n/g, '\r\n') : field.value);
        }
        fire(form, 'formdata', { bubbles: true, formData: this }, window.FormDataEvent);
    }
    append(name, value, file) { this[S].push([`${name}`, value instanceof Blob ? (value instanceof File && file === undefined ? value : new File([value], file ?? 'blob', { type: value.type })) : `${value}`]); }
    set(name, value, file) {
        const at = this[S].findIndex(one => one[0] === `${name}`);
        this.append(name, value, file);
        if (at < 0) return;
        const fresh = this[S].pop();
        this[S][at] = fresh;
        this[S].splice(0, this[S].length, ...this[S].filter((one, index) => index <= at || one[0] !== fresh[0]));
    }
    get(name) { return this[S].find(one => one[0] === `${name}`)?.[1] ?? null; }
    getAll(name) { return this[S].filter(one => one[0] === `${name}`).map(one => one[1]); }
    has(name) { return this[S].some(one => one[0] === `${name}`); }
    delete(name) { hide(this, S, this[S].filter(one => one[0] !== `${name}`)); }
    forEach(run, self) { for (const [name, value] of this[S]) Reflect.apply(run, self, [value, name, this]); }
    *entries() { for (const one of this[S]) yield [one[0], one[1]]; }
    *keys() { for (const one of this[S]) yield one[0]; }
    *values() { for (const one of this[S]) yield one[1]; }
    [Symbol.iterator]() { return this.entries(); }
}

// ───────── Адреса ─────────

const urlParts = ['href', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash'];
class URL {
    constructor(text, base) {
        const parts = $.url(`${text}`, base === undefined ? null : `${base}`);
        if (!parts) throw new TypeError(`Failed to construct 'URL': Invalid URL`);
        hide(this, S, parts);
    }
    get origin() { return this[S][10]; }
    get searchParams() {
        const url = this;
        return url[S].params ||= Object.assign(new URLSearchParams(url.search), { [PATH]: () => change(url, 'search', url[S].params.toString()) });
    }
    toString() { return this[S][0]; }
    toJSON() { return this[S][0]; }
    static canParse(text, base) { return !!$.url(`${text}`, base === undefined ? null : `${base}`); }
    static parse(text, base) { return URL.canParse(text, base) ? new URL(text, base) : null; }
    static createObjectURL(blob) { return $.keepBlob(blob[S].bytes, blob.type); }
    static revokeObjectURL(url) { $.dropBlob(`${url}`); }
}
function change(url, name, value) {
    const params = url[S].params;
    const parts = name === 'href' ? $.url(`${value}`, null) : $.urlSet(url[S][0], name, `${value}`);
    if (!parts) throw new TypeError(`Failed to set the 'href' property on 'URL': Invalid URL`);
    parts.params = params;
    url[S] = parts;
}
urlParts.forEach((name, at) => Object.defineProperty(URL.prototype, name, {
    get() { return this[S][at]; },
    set(value) { change(this, name, value); if (this[S].params && (name === 'href' || name === 'search')) this[S].params[S] = pairs(this[S][8]); },
    enumerable: true, configurable: true,
}));
for (const name of ['origin', 'searchParams', 'toString', 'toJSON']) Object.defineProperty(URL.prototype, name, { enumerable: true });
// Ссылка на странице — тоже адрес, который можно читать и менять по частям.
for (const name of ['HTMLAnchorElement', 'HTMLAreaElement']) {
    urlParts.forEach((part, at) => Object.defineProperty(window[name].prototype, part, {
        get() { const href = this.getAttribute('href'); return href === null ? '' : ($.url(href, document.baseURI)?.[at] ?? (at ? '' : href)); },
        set(value) { this.setAttribute('href', at ? $.urlSet(this.href, part, `${value}`)[0] : value); },
        configurable: true,
    }));
    extend(name, {
        get origin() { return $.url(this.href, null)?.[10] ?? ''; },
        toString() { return this.href; },
    });
}
extend('HTMLAnchorElement', { get text() { return this.textContent; }, set text(value) { this.textContent = value; } });
const pairs = text => text.replace(/^\?/, '').split('&').filter(Boolean).map(one => { const at = one.indexOf('='); return at < 0 ? [$.unescape(one, true), ''] : [$.unescape(one.slice(0, at), true), $.unescape(one.slice(at + 1), true)]; });
class URLSearchParams {
    constructor(from = '') {
        let list;
        if (typeof from === 'object' && from !== null) list = typeof from[Symbol.iterator] === 'function' ? [...from].map(one => [`${one[0]}`, `${one[1]}`]) : Object.keys(from).map(name => [name, `${from[name]}`]);
        else list = pairs(`${from}`);
        hide(this, S, list);
        hide(this, PATH, null);
    }
    get size() { return this[S].length; }
    append(name, value) { this[S].push([`${name}`, `${value}`]); this[PATH]?.(); }
    delete(name, value) { this[S] = this[S].filter(one => one[0] !== `${name}` || (value !== undefined && one[1] !== `${value}`)); this[PATH]?.(); }
    get(name) { return this[S].find(one => one[0] === `${name}`)?.[1] ?? null; }
    getAll(name) { return this[S].filter(one => one[0] === `${name}`).map(one => one[1]); }
    has(name, value) { return this[S].some(one => one[0] === `${name}` && (value === undefined || one[1] === `${value}`)); }
    set(name, value) {
        const at = this[S].findIndex(one => one[0] === `${name}`);
        if (at < 0) return this.append(name, value);
        this[S][at] = [`${name}`, `${value}`];
        this[S] = this[S].filter((one, index) => index <= at || one[0] !== `${name}`);
        this[PATH]?.();
    }
    sort() { this[S].sort((a, b) => a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0); this[PATH]?.(); }
    forEach(run, self) { for (const [name, value] of this[S]) Reflect.apply(run, self, [value, name, this]); }
    *entries() { for (const one of this[S]) yield [one[0], one[1]]; }
    *keys() { for (const one of this[S]) yield one[0]; }
    *values() { for (const one of this[S]) yield one[1]; }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this[S].map(one => `${$.escape(one[0])}=${$.escape(one[1])}`).join('&'); }
}
show(FormData, URL, URLSearchParams);
window.webkitURL = URL;

// ───────── Байты и файлы ─────────

const bytesOf = value => value instanceof ArrayBuffer ? new Uint8Array(value) : ArrayBuffer.isView(value) ? new Uint8Array(value.buffer, value.byteOffset, value.byteLength) : null;
function glue(parts) {
    const all = parts.map(part => part instanceof Blob ? part[S].bytes : bytesOf(part) ?? new Uint8Array($.encode(`${part}`)));
    if (all.length === 1) return all[0].slice();
    const result = new Uint8Array(all.reduce((sum, one) => sum + one.length, 0));
    let at = 0;
    for (const one of all) { result.set(one, at); at += one.length; }
    return result;
}
class Blob {
    constructor(parts = [], options) { hide(this, S, { bytes: glue([...parts]), type: `${options?.type ?? ''}`.toLowerCase() }); }
    get size() { return this[S].bytes.length; }
    get type() { return this[S].type; }
    slice(from, to, type = '') { return new Blob([this[S].bytes.slice(from, to)], { type }); }
    async arrayBuffer() { return this[S].bytes.slice().buffer; }
    async bytes() { return this[S].bytes.slice(); }
    async text() { return $.decode(this[S].bytes); }
    stream() { return streamOf(this[S].bytes); }
}
class File extends Blob {
    constructor(parts, name, options) { super(parts, options); this[S].name = `${name}`; this[S].time = options?.lastModified ?? Date.now(); }
    get name() { return this[S].name; }
    get lastModified() { return this[S].time; }
    get webkitRelativePath() { return ''; }
}
class FileReader extends EventTarget {
    constructor() { super(); this.readyState = 0; this.result = null; this.error = null; }
    abort() { this.readyState = 2; }
    #read(blob, turn) {
        this.readyState = 1;
        $.task(() => {
            if (this.readyState !== 1) return;
            this.result = turn(blob[S].bytes, blob.type);
            this.readyState = 2;
            const init = { lengthComputable: true, loaded: blob.size, total: blob.size };
            fire(this, 'load', init, ProgressEvent);
            fire(this, 'loadend', init, ProgressEvent);
        });
    }
    readAsText(blob, label) { this.#read(blob, bytes => $.decode(bytes, label)); }
    readAsArrayBuffer(blob) { this.#read(blob, bytes => bytes.slice().buffer); }
    readAsBinaryString(blob) { this.#read(blob, bytes => String.fromCharCode(...bytes)); }
    readAsDataURL(blob) { this.#read(blob, (bytes, type) => `data:${type || 'application/octet-stream'};base64,${$.base64(bytes)}`); }
}
['EMPTY', 'LOADING', 'DONE'].forEach((name, number) => { FileReader[name] = FileReader.prototype[name] = number; });
listen(FileReader.prototype, ['load', 'loadend', 'loadstart', 'progress', 'error', 'abort']);
class TextEncoder {
    get encoding() { return 'utf-8'; }
    encode(text = '') { return new Uint8Array($.encode(`${text}`)); }
    encodeInto(text, to) { const bytes = this.encode(text).subarray(0, to.length); to.set(bytes); return { read: text.length, written: bytes.length }; }
}
class TextDecoder {
    constructor(label = 'utf-8', { fatal = false, ignoreBOM = false } = {}) { const name = `${label}`.trim().toLowerCase(); hide(this, S, { name: name === 'utf8' || name === 'unicode-1-1-utf-8' ? 'utf-8' : name, fatal: !!fatal, ignoreBOM: !!ignoreBOM, rest: [] }); }
    get encoding() { return this[S].name; }
    get fatal() { return this[S].fatal; }
    get ignoreBOM() { return this[S].ignoreBOM; }
    // Текст может приходить кусками, и буква из нескольких байтов разрывается между ними: её начало ждёт следующего куска в `rest`.
    decode(from, options) {
        const state = this[S], fresh = from === undefined ? new Uint8Array(0) : bytesOf(from);
        let bytes = fresh;
        if (state.rest.length) { bytes = new Uint8Array(state.rest.length + fresh.length); bytes.set(state.rest); bytes.set(fresh, state.rest.length); state.rest = []; }
        if (options?.stream) {
            const size = bytes.length;
            let cut = size;
            if (state.name === 'utf-8') {
                let at = size - 1;
                while (at > 0 && at > size - 4 && (bytes[at] & 0xC0) === 0x80) at--;
                const need = bytes[at] >= 0xF0 ? 4 : bytes[at] >= 0xE0 ? 3 : bytes[at] >= 0xC0 ? 2 : 1;
                if (at >= 0 && at + need > size) cut = at;
            } else if (state.name.startsWith('utf-16')) cut = size & ~1;
            if (cut < size) { state.rest = [...bytes.subarray(cut)]; bytes = bytes.subarray(0, cut); }
        }
        const text = bytes.length ? $.decode(bytes, state.name) : '';
        if (state.fatal && text.includes('\uFFFD')) throw new TypeError("Failed to execute 'decode' on 'TextDecoder': The encoded data was not valid.");
        return text;
    }
}
// Поток, который отдаёт готовое одним куском.
// Обещание, которое исполняет кто-то снаружи: `late.good(…)`.
const later = () => { const late = {}; late.promise = new Promise((good, bad) => Object.assign(late, { good, bad })); when(late.promise, undefined, () => {}); return late; };
// ── Потоки. Источник кладёт куски в очередь, читатель забирает; очередь пуста — читатель ждёт в `wait`.
function serve(state) {
    while (state.wait.length && (state.queue.length || state.done || state.failed)) {
        const one = state.wait.shift();
        if (state.queue.length) one.good({ value: state.queue.shift(), done: false }); else if (state.failed) one.bad(state.error); else one.good({ value: undefined, done: true });
    }
    if (!state.queue.length && state.done) state.closed.good();
    if (state.failed) state.closed.bad(state.error);
}
// Попросить у источника ещё, если он не занят прошлой просьбой.
function ask(state) {
    if (state.busy || !state.ready || state.done || state.failed || !state.source.pull || !state.wait.length && state.queue.length >= state.room) return;
    state.busy = true;
    when(new Promise(good => good(state.source.pull(state.control))), () => { state.busy = false; if (state.wait.length || state.queue.length < state.room) ask(state); }, error => { state.busy = false; state.control.error(error); });
}
const ReadableStreamDefaultController = kind('ReadableStreamDefaultController', {
    get desiredSize() { const state = this[S]; return state.failed ? null : state.done ? 0 : state.room - state.queue.length; },
    enqueue(value) { const state = this[S]; if (state.done || state.failed) throw new TypeError("Failed to execute 'enqueue' on 'ReadableStreamDefaultController': Cannot enqueue a chunk into a closed readable stream"); state.queue.push(value); serve(state); },
    close() { const state = this[S]; if (state.done || state.failed) throw new TypeError("Failed to execute 'close' on 'ReadableStreamDefaultController': Cannot close a closed readable stream"); state.done = true; serve(state); },
    error(error) { const state = this[S]; if (!state.done && !state.failed) { Object.assign(state, { failed: true, error, queue: [] }); serve(state); } },
});
class ReadableStreamDefaultReader {
    constructor(stream) {
        if (stream.locked) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': ReadableStreamDefaultReader constructor can only accept readable streams that are not yet locked to a reader");
        stream[S].locked = true;
        hide(this, S, { stream });
    }
    get closed() { return this[S].stream[S].closed.promise; }
    read() {
        const state = this[S].stream?.[S];
        if (!state) return Promise.reject(new TypeError('This readable stream reader has been released and cannot be used to read from its previous owner stream'));
        const one = later();
        state.wait.push(one);
        serve(state);
        ask(state);
        return one.promise;
    }
    releaseLock() { const { stream } = this[S]; if (stream) stream[S].locked = false; this[S].stream = null; }
    async cancel(why) { const { stream } = this[S]; if (stream) { stream[S].locked = false; await stream.cancel(why); stream[S].locked = true; } }
}
class ReadableStream {
    constructor(source = {}, { highWaterMark = 1 } = {}) {
        const state = { source: source ?? {}, room: highWaterMark, queue: [], wait: [], done: false, failed: false, locked: false, busy: false, ready: false, closed: later() };
        hide(this, S, state);
        state.control = like(ReadableStreamDefaultController, state);
        const start = state.source.start?.(state.control);
        when(Promise.resolve(start), () => { state.ready = true; ask(state); }, error => state.control.error(error));
    }
    static from(list) { const walk = list[Symbol.asyncIterator]?.() ?? list[Symbol.iterator](); return new ReadableStream({ async pull(control) { const { value, done } = await walk.next(); if (done) control.close(); else control.enqueue(await value); }, async cancel() { await walk.return?.(); } }, { highWaterMark: 0 }); }
    get locked() { return this[S].locked; }
    getReader() { return new ReadableStreamDefaultReader(this); }
    async cancel(why) {
        const state = this[S];
        if (state.locked) throw new TypeError("Failed to execute 'cancel' on 'ReadableStream': Cannot cancel a locked stream");
        if (state.done || state.failed) return;
        Object.assign(state, { done: true, queue: [] });
        serve(state);
        await state.source.cancel?.(why);
    }
    async pipeTo(target, { preventClose = false, preventAbort = false, preventCancel = false, signal } = {}) {
        const reader = this.getReader(), writer = target.getWriter();
        try {
            for (;;) {
                signal?.throwIfAborted();
                await writer.ready;
                const { value, done } = await reader.read();
                if (done) break;
                await writer.write(value);
            }
            if (!preventClose) await writer.close();
        } catch (error) {
            if (!preventAbort) await writer.abort(error).catch(() => {});
            if (!preventCancel) await reader.cancel(error).catch(() => {});
            throw error;
        } finally { reader.releaseLock(); writer.releaseLock(); }
    }
    pipeThrough({ readable, writable }, options) { this.pipeTo(writable, options).catch(() => {}); return readable; }
    tee() {
        const reader = this.getReader(), ends = [], next = async () => { const { value, done } = await reader.read(); for (const end of ends) try { if (done) end.close(); else end.enqueue(value); } catch { /* эту половину уже закрыли */ } };
        return [0, 1].map(() => new ReadableStream({ start(control) { ends.push(control); }, pull: next }));
    }
    async *[Symbol.asyncIterator]() { const reader = this.getReader(); try { for (;;) { const { value, done } = await reader.read(); if (done) return; yield value; } } finally { reader.releaseLock(); } }
    values() { return this[Symbol.asyncIterator](); }
}
const WritableStreamDefaultController = kind('WritableStreamDefaultController', { get signal() { return this[S].stop.signal; }, error(error) { failWrite(this[S], error); } });
function failWrite(state, error) { if (!state.failed && !state.done) { Object.assign(state, { failed: true, error }); state.closed.bad(error); } }
// Записи идут строго по очереди: следующая начинается, когда приёмник справился с прошлой.
const after = (state, run) => state.last = when(state.last, () => { if (state.failed) throw state.error; return run(); });
class WritableStreamDefaultWriter {
    constructor(stream) { if (stream.locked) throw new TypeError("Failed to construct 'WritableStreamDefaultWriter': Cannot create a stream writer when the stream is locked"); stream[S].locked = true; hide(this, S, { stream }); }
    #state() { const { stream } = this[S]; if (!stream) throw new TypeError('This writable stream writer has been released and cannot be used'); return stream[S]; }
    get closed() { return this.#state().closed.promise; }
    get ready() { return when(this.#state().last, () => {}, () => {}); }
    get desiredSize() { const state = this.#state(); return state.failed ? null : state.done ? 0 : state.room; }
    write(value) { const state = this.#state(); if (state.done) return Promise.reject(new TypeError('Cannot write to a closed writable stream')); const wrote = after(state, () => state.sink.write?.(value, state.control)); when(wrote, undefined, error => failWrite(state, error)); return wrote; }
    close() { const state = this.#state(); if (state.done) return Promise.reject(new TypeError('Cannot close a closed writable stream')); const closed = after(state, () => state.sink.close?.()); state.done = true; when(closed, () => state.closed.good(), error => { state.closed.bad(error); }); return closed; }
    abort(why) { return this[S].stream ? stopWrite(this[S].stream, why) : Promise.reject(new TypeError('This writable stream writer has been released and cannot be used')); }
    releaseLock() { if (this[S].stream) this[S].stream[S].locked = false; this[S].stream = null; }
}
async function stopWrite(stream, why) { const state = stream[S]; if (state.done || state.failed) return; failWrite(state, why); state.stop.abort(why); await state.sink.abort?.(why); }
class WritableStream {
    constructor(sink = {}, { highWaterMark = 1 } = {}) {
        const state = { sink: sink ?? {}, room: highWaterMark, failed: false, done: false, locked: false, closed: later(), stop: new AbortController() };
        hide(this, S, state);
        state.control = like(WritableStreamDefaultController, state);
        state.last = Promise.resolve(state.sink.start?.(state.control));
        when(state.last, undefined, error => failWrite(state, error));
    }
    get locked() { return this[S].locked; }
    getWriter() { return new WritableStreamDefaultWriter(this); }
    async abort(why) { if (this[S].locked) throw new TypeError("Failed to execute 'abort' on 'WritableStream': Cannot abort a stream that already has a writer"); await stopWrite(this, why); }
    async close() { const writer = this.getWriter(); try { await writer.close(); } finally { writer.releaseLock(); } }
}
class TransformStream {
    constructor(work = {}, forWrite, forRead) {
        let output;
        const readable = new ReadableStream({ start(control) { output = control; } }, forRead ?? { highWaterMark: 0 });
        const control = { enqueue: value => output.enqueue(value), error: error => { output.error(error); failWrite(writable[S], error); }, terminate: () => { output.close(); failWrite(writable[S], new TypeError('The transform stream has been terminated')); }, get desiredSize() { return output.desiredSize; } };
        const writable = new WritableStream({
            start: () => work?.start?.(control),
            async write(value) { try { if (work?.transform) await work.transform(value, control); else output.enqueue(value); } catch (error) { output.error(error); throw error; } },
            async close() { await work?.flush?.(control); try { output.close(); } catch { /* уже закрыт */ } },
            abort: why => output.error(why),
        }, forWrite);
        hide(this, S, { readable, writable });
    }
    get readable() { return this[S].readable; }
    get writable() { return this[S].writable; }
}
class TextEncoderStream extends TransformStream { constructor() { const coder = new TextEncoder(); super({ transform(text, control) { const bytes = coder.encode(`${text}`); if (bytes.length) control.enqueue(bytes); } }); } get encoding() { return 'utf-8'; } }
class TextDecoderStream extends TransformStream {
    constructor(name = 'utf-8', options) { const coder = new TextDecoder(name, options); super({ transform(bytes, control) { const text = coder.decode(bytes, { stream: true }); if (text) control.enqueue(text); }, flush(control) { const text = coder.decode(); if (text) control.enqueue(text); } }); this[S].coder = coder; }
    get encoding() { return this[S].coder.encoding; }
}
class CountQueuingStrategy { constructor({ highWaterMark }) { this.highWaterMark = highWaterMark; } size() { return 1; } }
class ByteLengthQueuingStrategy { constructor({ highWaterMark }) { this.highWaterMark = highWaterMark; } size(value) { return value.byteLength; } }
const streamOf = bytes => new ReadableStream({ start(control) { if (bytes.length) control.enqueue(bytes); control.close(); } });
show(Blob, File, FileReader, TextEncoder, TextDecoder);
// Тело запроса: байты и вид содержимого.
function bodyOf(body) {
    if (body == null) return [null, ''];
    if (body instanceof Blob) return [body[S].bytes, body.type];
    if (body instanceof URLSearchParams) return [$.encode(body.toString()), 'application/x-www-form-urlencoded;charset=UTF-8'];
    if (body instanceof FormData) {
        const mark = `----TSafari${Math.random().toString(36).slice(2)}`, parts = [], quote = text => text.replace(/\r?\n/g, '%0D%0A').replace(/"/g, '%22');
        for (const [name, value] of body[S]) {
            parts.push(`--${mark}\r\nContent-Disposition: form-data; name="${quote(name)}"`);
            if (value instanceof File) parts.push(`; filename="${quote(value.name)}"\r\nContent-Type: ${value.type || 'application/octet-stream'}`);
            parts.push('\r\n\r\n', value, '\r\n');
        }
        parts.push(`--${mark}--\r\n`);
        return [glue(parts), `multipart/form-data; boundary=${mark}`];
    }
    return bytesOf(body) ? [bytesOf(body), ''] : [$.encode(`${body}`), 'text/plain;charset=UTF-8'];
}

// ───────── Прерывание ─────────

class AbortSignal extends EventTarget {
    get aborted() { return !!this[S]; }
    get reason() { return this[S]?.reason; }
    throwIfAborted() { if (this[S]) throw this[S].reason; }
    static abort(reason) { const signal = new AbortSignal(); abort(signal, reason); return signal; }
    static timeout(time) { const signal = new AbortSignal(); setTimeout(() => abort(signal, new DOMException('signal timed out', 'TimeoutError')), time); return signal; }
    static any(list) { const signal = new AbortSignal(); for (const one of list) { if (one.aborted) { abort(signal, one.reason); break; } one.addEventListener('abort', () => abort(signal, one.reason), { once: true }); } return signal; }
}
listen(AbortSignal.prototype, ['abort']);
function abort(signal, reason) {
    if (signal[S]) return;
    hide(signal, S, { reason: reason === undefined ? new DOMException('signal is aborted without reason', 'AbortError') : reason });
    fire(signal, 'abort');
}
class AbortController {
    constructor() { hide(this, S, new AbortSignal()); }
    get signal() { return this[S]; }
    abort(reason) { abort(this[S], reason); }
}
show(AbortSignal, AbortController, ReadableStream, ReadableStreamDefaultReader, WritableStream, WritableStreamDefaultWriter, TransformStream, TextEncoderStream, TextDecoderStream, CountQueuingStrategy, ByteLengthQueuingStrategy);

// ───────── Запросы ─────────

class Headers {
    constructor(from) {
        hide(this, S, []);
        if (from == null) return;
        for (const [name, value] of typeof from[Symbol.iterator] === 'function' ? from : Object.entries(from)) this.append(name, value);
    }
    append(name, value) {
        name = `${name}`.toLowerCase();
        const old = this[S].find(one => one[0] === name);
        value = `${value}`.trim();
        if (old) old[1] += `, ${value}`; else this[S].push([name, value]);
    }
    set(name, value) { this.delete(name); this.append(name, value); }
    get(name) { return this[S].find(one => one[0] === `${name}`.toLowerCase())?.[1] ?? null; }
    has(name) { return this.get(name) !== null; }
    delete(name) { this[S] = this[S].filter(one => one[0] !== `${name}`.toLowerCase()); }
    getSetCookie() { return []; }
    forEach(run, self) { for (const [name, value] of this) Reflect.apply(run, self, [value, name, this]); }
    *entries() { for (const one of this[S].slice().sort((a, b) => a[0] < b[0] ? -1 : 1)) yield [one[0], one[1]]; }
    *keys() { for (const one of this.entries()) yield one[0]; }
    *values() { for (const one of this.entries()) yield one[1]; }
    [Symbol.iterator]() { return this.entries(); }
}
const headersFrom = text => new Headers(text.split('\r\n').filter(Boolean).map(line => { const at = line.indexOf(':'); return [line.slice(0, at), line.slice(at + 1)]; }));
// Общее у запроса и ответа: тело, которое читают один раз.
class Body {
    get bodyUsed() { return this[S].used; }
    get body() { const { bytes, stream } = this[S]; return stream || bytes && (this[S].stream ||= streamOf(bytesOf(bytes) ?? new Uint8Array(0))); }
    // Все байты разом. Тело из потока сначала дочитываем до конца.
    async #take() {
        const state = this[S];
        if (state.used || state.stream?.locked) throw new TypeError('body stream already read');
        state.used = true;
        if (state.bytes || !state.stream) return bytesOf(state.bytes) ?? new Uint8Array(0);
        const parts = [];
        for await (const part of state.stream) parts.push(part);
        const all = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
        parts.reduce((at, part) => (all.set(part, at), at + part.length), 0);
        return all;
    }
    async arrayBuffer() { return (await this.#take()).slice().buffer; }
    async bytes() { return (await this.#take()).slice(); }
    async blob() { return new Blob([await this.#take()], { type: this.headers.get('content-type') ?? '' }); }
    async text() { return $.decode(await this.#take()); }
    async json() { return JSON.parse($.decode(await this.#take())); }
    async formData() { const data = new FormData(); for (const [name, value] of new URLSearchParams($.decode(await this.#take()))) data.append(name, value); return data; }
}
const bodyMembers = ['bodyUsed', 'body', 'arrayBuffer', 'bytes', 'blob', 'text', 'json', 'formData'];
class Request extends Body {
    constructor(from, init = {}) {
        super();
        const old = from instanceof Request ? from : null, url = $.url(old ? old.url : `${from}`, document.baseURI);
        if (!url) throw new TypeError(`Failed to parse URL from ${from}`);
        const [bytes, type] = init.body == null ? [old?.[S].bytes ?? null, ''] : bodyOf(init.body);
        hide(this, S, { bytes, used: false, url: url[0] });
        this.method = `${init.method ?? old?.method ?? 'GET'}`;
        if (/^(get|post|put|delete|head|options)$/i.test(this.method)) this.method = this.method.toUpperCase();
        this.headers = new Headers(init.headers ?? old?.headers);
        if (type && !this.headers.has('content-type')) this.headers.set('content-type', type);
        this.signal = init.signal ?? old?.signal ?? new AbortSignal();
        for (const [name, usual] of [['credentials', 'same-origin'], ['mode', 'cors'], ['cache', 'default'], ['redirect', 'follow'], ['referrer', 'about:client'], ['integrity', ''], ['keepalive', false], ['destination', '']]) this[name] = init[name] ?? old?.[name] ?? usual;
    }
    get url() { return this[S].url; }
    clone() { return new Request(this); }
}
class Response extends Body {
    constructor(body = null, init = {}) {
        super();
        const [bytes, type] = body instanceof ReadableStream ? [null, ''] : bodyOf(body);
        hide(this, S, { bytes, used: false, stream: body instanceof ReadableStream ? body : null });
        this.status = init.status ?? 200;
        this.statusText = init.statusText ?? '';
        this.headers = new Headers(init.headers);
        if (type && !this.headers.has('content-type')) this.headers.set('content-type', type);
        this.type = 'default';
        this.url = '';
        this.redirected = false;
    }
    get ok() { return this.status >= 200 && this.status < 300; }
    clone() { const copy = new Response(this[S].bytes, this); copy.url = this.url; copy.type = this.type; return copy; }
    static error() { const answer = new Response(); answer.status = 0; answer.type = 'error'; return answer; }
    static json(data, init) { return new Response(JSON.stringify(data), { ...init, headers: { 'content-type': 'application/json', ...init?.headers } }); }
    static redirect(url, status = 302) { return new Response(null, { status, headers: { location: url } }); }
}
for (const name of bodyMembers) for (const Kind of [Request, Response]) Object.defineProperty(Kind.prototype, name, Object.getOwnPropertyDescriptor(Body.prototype, name));
Object.setPrototypeOf(Request.prototype, Object.prototype);
Object.setPrototypeOf(Response.prototype, Object.prototype);
show(Headers, Request, Response);
function fetch(from, init) {
    return new Promise((good, bad) => {
        const request = new Request(from, init), { signal } = request;
        if (signal.aborted) return bad(signal.reason);
        const id = $.request(request.method, request.url, [...request.headers].flat(), request[S].bytes, request.credentials !== 'omit', (status, reason, url, headers, bytes) => {
            if (!status) return bad(new TypeError('Failed to fetch'));
            const answer = new Response(null, { status, statusText: reason, headers: headersFrom(headers) });
            answer[S].bytes = bytes;
            answer.url = url;
            answer.redirected = url !== request.url.split('#')[0];
            answer.type = 'basic';
            good(answer);
        });
        signal.addEventListener('abort', () => { $.abort(id); bad(signal.reason); }, { once: true });
    });
}
hide(window, 'fetch', fetch);
class XMLHttpRequestEventTarget extends EventTarget {}
listen(XMLHttpRequestEventTarget.prototype, ['load', 'loadend', 'loadstart', 'progress', 'error', 'abort', 'timeout']);
class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}
class XMLHttpRequest extends XMLHttpRequestEventTarget {
    constructor() {
        super();
        hide(this, S, { ready: 0, status: 0, reason: '', url: '', headers: '', bytes: null, type: '', id: 0, asks: [], upload: new XMLHttpRequestUpload() });
        this.timeout = 0;
        this.withCredentials = false;
    }
    get readyState() { return this[S].ready; }
    get status() { return this[S].status; }
    get statusText() { return this[S].reason; }
    get responseURL() { return this[S].url; }
    get upload() { return this[S].upload; }
    get responseType() { return this[S].type; }
    set responseType(type) { this[S].type = `${type}`; }
    get responseText() {
        const state = this[S];
        if (state.type && state.type !== 'text') throw new DOMException("The value is only accessible if the object's 'responseType' is '' or 'text'.", 'InvalidStateError');
        return state.bytes ? state.text ??= $.decode(state.bytes, /charset=([^;]+)/i.exec(state.headers)?.[1]) : '';
    }
    get responseXML() {
        const state = this[S], type = state.mime ?? this.getResponseHeader('content-type') ?? 'text/xml';
        if (!state.bytes || !/\bxml\b/i.test(type) && state.type !== 'document') return null;
        const text = $.decode(state.bytes);
        return state.document ??= readAs(text, type);
    }
    get response() {
        const state = this[S];
        if (!state.type || state.type === 'text') return this.responseText;
        if (state.ready !== 4 || !state.bytes) return null;
        if (state.value === undefined) {
            if (state.type === 'json') { try { state.value = JSON.parse($.decode(state.bytes)); } catch { state.value = null; } }
            else if (state.type === 'arraybuffer') state.value = state.bytes;
            else if (state.type === 'blob') state.value = new Blob([state.bytes], { type: this.getResponseHeader('content-type') ?? '' });
            else if (state.type === 'document') state.value = this.responseXML;
        }
        return state.value;
    }
    open(method, url, wait = true) {
        const full = $.url(`${url}`, document.baseURI);
        if (!full) throw new DOMException("Failed to execute 'open' on 'XMLHttpRequest': Invalid URL", 'SyntaxError');
        const state = this[S];
        if (state.id) $.abort(state.id);
        Object.assign(state, { method: `${method}`.toUpperCase(), target: full[0], wait, asks: [], status: 0, reason: '', url: '', headers: '', bytes: null, text: undefined, value: undefined, document: undefined, id: 0, sent: false });
        turn(this, 1);
    }
    setRequestHeader(name, value) {
        if (this[S].ready !== 1) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError');
        const old = this[S].asks.find(one => one[0].toLowerCase() === `${name}`.toLowerCase());
        if (old) old[1] += `, ${value}`; else this[S].asks.push([`${name}`, `${value}`]);
    }
    overrideMimeType(type) { this[S].mime = `${type}`; }
    getResponseHeader(name) { return headersFrom(this[S].headers).get(name); }
    getAllResponseHeaders() { return [...headersFrom(this[S].headers)].map(one => `${one[0]}: ${one[1]}\r\n`).join(''); }
    send(body = null) {
        const state = this[S];
        if (state.ready !== 1 || state.sent) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError');
        const [bytes, type] = state.method === 'GET' || state.method === 'HEAD' ? [null, ''] : bodyOf(body);
        if (type && !state.asks.some(one => one[0].toLowerCase() === 'content-type')) state.asks.push(['Content-Type', type]);
        state.sent = true;
        let clock = 0;
        const end = (kind, loaded = 0) => {
            state.id = 0;
            clearTimeout(clock);
            const init = { lengthComputable: loaded > 0, loaded, total: loaded };
            if (kind === 'load') fire(this, 'progress', init, ProgressEvent);
            turn(this, 4);
            fire(this, kind, init, ProgressEvent);
            fire(this, 'loadend', init, ProgressEvent);
        };
        state.end = end;
        fire(this, 'loadstart', {}, ProgressEvent);
        state.id = $.request(state.method, state.target, state.asks.flat(), bytes, true, (status, reason, url, headers, bytes) => {
            if (!status) return end('error');
            Object.assign(state, { status, reason, url, headers });
            turn(this, 2);
            state.bytes = bytes;
            turn(this, 3);
            end('load', bytes.byteLength);
        });
        if (this.timeout) clock = setTimeout(() => { if (state.id) { $.abort(state.id); Object.assign(state, { status: 0, bytes: null }); end('timeout'); } }, this.timeout);
    }
    abort() {
        const state = this[S];
        if (state.id) { $.abort(state.id); Object.assign(state, { status: 0, bytes: null, headers: '' }); state.end('abort'); }
        state.ready = 0;
    }
}
function turn(request, ready) { request[S].ready = ready; fire(request, 'readystatechange'); }
['UNSENT', 'OPENED', 'HEADERS_RECEIVED', 'LOADING', 'DONE'].forEach((name, number) => { XMLHttpRequest[name] = XMLHttpRequest.prototype[name] = number; });
listen(XMLHttpRequest.prototype, ['readystatechange']);
show(XMLHttpRequestEventTarget, XMLHttpRequestUpload, XMLHttpRequest);

// ───────── Наблюдатели ─────────

const watchers = new Set(), sights = new Set(), sizes = new Set();
class MutationObserver {
    constructor(run) {
        if (typeof run !== 'function') throw new TypeError("Failed to construct 'MutationObserver': parameter 1 is not of type 'Function'.");
        hide(this, S, { run, nodes: [], queue: [] });
    }
    observe(node, options = {}) {
        if (!$.isNode(node)) throw new TypeError("Failed to execute 'observe' on 'MutationObserver': parameter 1 is not of type 'Node'.");
        const want = { childList: !!options.childList, subtree: !!options.subtree, old: !!options.attributeOldValue, oldText: !!options.characterDataOldValue, filter: options.attributeFilter && [...options.attributeFilter] };
        want.attributes = options.attributes ?? !!(want.old || want.filter);
        want.characterData = options.characterData ?? want.oldText;
        if (!want.childList && !want.attributes && !want.characterData) throw new TypeError("The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
        const state = this[S];
        state.nodes = state.nodes.filter(one => one.node !== node);
        state.nodes.push({ node, want });
        watchers.add(this);
        $.watch(true);
    }
    disconnect() { this[S].nodes = []; this[S].queue = []; watchers.delete(this); if (!watchers.size) $.watch(false); }
    takeRecords() { $.records(); const list = this[S].queue; this[S].queue = []; return list; }
}
function sort(records) {
    for (const record of records) for (const watcher of watchers) {
        const found = watcher[S].nodes.find(({ node, want }) => want[record.type] && (node === record.target || want.subtree && node.contains(record.target)) && (record.type !== 'attributes' || !want.filter || want.filter.includes(record.attributeName)));
        if (!found) continue;
        const keep = record.type === 'attributes' ? found.want.old : record.type === 'characterData' ? found.want.oldText : true;
        watcher[S].queue.push(keep || record.oldValue === null ? record : { ...record, oldValue: null });
    }
}
const MutationRecord = kind('MutationRecord');
function deliver(records) {
    records.forEach(record => Object.setPrototypeOf(record, MutationRecord.prototype));
    sort(records);
    for (const watcher of [...watchers]) {
        const list = watcher[S].queue;
        if (!list.length) continue;
        watcher[S].queue = [];
        try { Reflect.apply(watcher[S].run, watcher, [list, watcher]); } catch (error) { report(error); }
    }
}
const rectOf = (x, y, width, height) => new DOMRect(x, y, width, height);
const IntersectionObserverEntry = kind('IntersectionObserverEntry', 'time target isIntersecting isVisible intersectionRatio boundingClientRect intersectionRect rootBounds');
class IntersectionObserver {
    constructor(run, options = {}) {
        const side = /^(-?[\d.]+)(px|%)?$/, margins = `${options.rootMargin || '0px'}`.trim().split(/\s+/).map(text => { const [, number, unit] = side.exec(text) ?? []; return number === undefined ? [0, 'px'] : [+number, unit || 'px']; });
        const levels = [].concat(options.threshold ?? 0).map(Number).sort((a, b) => a - b);
        hide(this, S, { run, root: options.root ?? null, margins: [0, 1, 2, 3].map(at => margins[at] ?? margins[at - 2] ?? margins[0]), levels: levels.length ? levels : [0], seen: new Map() });
    }
    get root() { return this[S].root; }
    get rootMargin() { return this[S].margins.map(one => one.join('')).join(' '); }
    get thresholds() { return this[S].levels; }
    observe(node) { if (!this[S].seen.has(node)) { this[S].seen.set(node, -1); sights.add(this); $.look(); } }
    unobserve(node) { this[S].seen.delete(node); if (!this[S].seen.size) sights.delete(this); }
    disconnect() { this[S].seen.clear(); sights.delete(this); }
    takeRecords() { return []; }
}
function look(watcher) {
    const { run, root, margins, levels, seen } = watcher[S], list = [];
    const [x, y, width, height] = root && root !== document ? $.rect(root) ?? [0, 0, 0, 0] : [0, 0, $.view(0), $.view(1)];
    const grow = (at, size) => margins[at][1] === '%' ? margins[at][0] * size / 100 : margins[at][0];
    const top = y - grow(0, height), right = x + width + grow(1, width), bottom = y + height + grow(2, height), left = x - grow(3, width);
    for (const [node, old] of seen) {
        const rect = $.rect(node), [a, b, w, h] = rect ?? [0, 0, 0, 0];
        const x1 = Math.max(a, left), y1 = Math.max(b, top), x2 = Math.min(a + w, right), y2 = Math.min(b + h, bottom);
        const inside = !!rect && x2 >= x1 && y2 >= y1, ratio = inside ? (w * h ? (x2 - x1) * (y2 - y1) / (w * h) : 1) : 0;
        // Ступень: сколько порогов пройдено. Сообщаем, только когда она изменилась.
        const step = inside ? levels.filter(level => ratio >= level).length || 0 : 0, now = inside ? step + 1 : 0;
        if (now === old) continue;
        seen.set(node, now);
        list.push(like(IntersectionObserverEntry, { target: node, time: $.now(), isVisible: false, isIntersecting: inside && (step > 0 || levels[0] === 0), intersectionRatio: ratio, boundingClientRect: rectOf(a, b, w, h), intersectionRect: inside ? rectOf(x1, y1, x2 - x1, y2 - y1) : rectOf(0, 0, 0, 0), rootBounds: rectOf(left, top, right - left, bottom - top) }));
    }
    if (list.length) try { Reflect.apply(run, watcher, [list, watcher]); } catch (error) { report(error); }
}
const ResizeObserverEntry = kind('ResizeObserverEntry', 'target contentRect contentBoxSize borderBoxSize devicePixelContentBoxSize'), ResizeObserverSize = kind('ResizeObserverSize', 'inlineSize blockSize');
class ResizeObserver {
    constructor(run) { hide(this, S, { run, seen: new Map() }); }
    observe(node) { this[S].seen.set(node, ''); sizes.add(this); $.look(); }
    unobserve(node) { this[S].seen.delete(node); if (!this[S].seen.size) sizes.delete(this); }
    disconnect() { this[S].seen.clear(); sizes.delete(this); }
}
function measure(watcher) {
    const { run, seen } = watcher[S], list = [];
    for (const [node, old] of seen) {
        const [left, top, width, height, fullWidth, fullHeight] = $.inner(node) ?? [0, 0, 0, 0, 0, 0], now = `${width} ${height}`;
        if (now === old) continue;
        seen.set(node, now);
        const box = [like(ResizeObserverSize, { inlineSize: width, blockSize: height })];
        list.push(like(ResizeObserverEntry, { target: node, contentRect: rectOf(left, top, width, height), contentBoxSize: box, devicePixelContentBoxSize: box, borderBoxSize: [like(ResizeObserverSize, { inlineSize: fullWidth, blockSize: fullHeight })] }));
    }
    if (list.length) try { Reflect.apply(run, watcher, [list, watcher]); } catch (error) { report(error); }
    return list.length > 0;
}
class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) { this.x = x; this.y = y; this.width = width; this.height = height; }
    get left() { return Math.min(this.x, this.x + this.width); }
    get right() { return Math.max(this.x, this.x + this.width); }
    get top() { return Math.min(this.y, this.y + this.height); }
    get bottom() { return Math.max(this.y, this.y + this.height); }
    toJSON() { const { x, y, width, height, left, right, top, bottom } = this; return { x, y, width, height, left, right, top, bottom }; }
    static fromRect({ x, y, width, height } = {}) { return new this(x, y, width, height); }
}
class DOMRect extends DOMRectReadOnly {}
class DOMPointReadOnly {
    constructor(x = 0, y = 0, z = 0, w = 1) { Object.assign(this, { x, y, z, w }); }
    static fromPoint({ x, y, z, w } = {}) { return new this(x, y, z, w); }
    matrixTransform(matrix) { const { a, b, c, d, e, f } = new DOMMatrix(matrix); return new DOMPoint(a * this.x + c * this.y + e * this.w, b * this.x + d * this.y + f * this.w, this.z, this.w); }
    toJSON() { const { x, y, z, w } = this; return { x, y, z, w }; }
}
class DOMPoint extends DOMPointReadOnly {}
// Преобразование на плоскости: [a c e] × [x y 1]. Перемены вроде `translate` возвращают новую матрицу, с `Self` в имени — меняют саму.
class DOMMatrixReadOnly {
    constructor(from) {
        const list = typeof from === 'string' ? $.matrix(from) : from && !from[Symbol.iterator] ? [from.a ?? from.m11 ?? 1, from.b ?? from.m12 ?? 0, from.c ?? from.m21 ?? 0, from.d ?? from.m22 ?? 1, from.e ?? from.m41 ?? 0, from.f ?? from.m42 ?? 0] : from ? [...from] : [1, 0, 0, 1, 0, 0];
        if (!list) throw new DOMException(`Failed to parse '${from}'.`, 'SyntaxError');
        [this.a, this.b, this.c, this.d, this.e, this.f] = list.length === 16 ? [0, 1, 4, 5, 12, 13].map(at => list[at]) : list;
    }
    static fromMatrix(from) { return new this(from); }
    static fromFloat32Array(from) { return new this(from); }
    static fromFloat64Array(from) { return new this(from); }
    get is2D() { return true; }
    get isIdentity() { return this.a === 1 && !this.b && !this.c && this.d === 1 && !this.e && !this.f; }
    multiply(by) { return new DOMMatrix(this).multiplySelf(by); }
    translate(x, y) { return new DOMMatrix(this).translateSelf(x, y); }
    scale(x, y) { return new DOMMatrix(this).scaleSelf(x, y); }
    rotate(angle) { return new DOMMatrix(this).rotateSelf(angle); }
    inverse() { return new DOMMatrix(this).invertSelf(); }
    flipX() { return this.multiply([-1, 0, 0, 1, 0, 0]); }
    flipY() { return this.multiply([1, 0, 0, -1, 0, 0]); }
    transformPoint(point) { return DOMPoint.fromPoint(point).matrixTransform(this); }
    toFloat32Array() { return new window.Float32Array(this.#all()); }
    toFloat64Array() { return new window.Float64Array(this.#all()); }
    #all() { return [this.a, this.b, 0, 0, this.c, this.d, 0, 0, 0, 0, 1, 0, this.e, this.f, 0, 1]; }
    toJSON() { const { a, b, c, d, e, f, is2D, isIdentity } = this; return { a, b, c, d, e, f, m11: a, m12: b, m21: c, m22: d, m33: 1, m41: e, m42: f, m44: 1, is2D, isIdentity }; }
    toString() { return `matrix(${[this.a, this.b, this.c, this.d, this.e, this.f].join(', ')})`; }
}
for (const [name, short] of Object.entries({ m11: 'a', m12: 'b', m21: 'c', m22: 'd', m41: 'e', m42: 'f' })) Object.defineProperty(DOMMatrixReadOnly.prototype, name, { get() { return this[short]; }, set(value) { this[short] = +value; }, enumerable: true, configurable: true });
for (const [name, value] of Object.entries({ m13: 0, m14: 0, m23: 0, m24: 0, m31: 0, m32: 0, m33: 1, m34: 0, m43: 0, m44: 1 })) Object.defineProperty(DOMMatrixReadOnly.prototype, name, { get() { return value; }, enumerable: true, configurable: true });
class DOMMatrix extends DOMMatrixReadOnly {
    multiplySelf(by) { const { a, b, c, d, e, f } = this, m = new DOMMatrixReadOnly(by); return Object.assign(this, { a: a * m.a + c * m.b, b: b * m.a + d * m.b, c: a * m.c + c * m.d, d: b * m.c + d * m.d, e: a * m.e + c * m.f + e, f: b * m.e + d * m.f + f }); }
    preMultiplySelf(by) { return Object.assign(this, new DOMMatrix(by).multiplySelf(this)); }
    translateSelf(x = 0, y = 0) { return this.multiplySelf([1, 0, 0, 1, x, y]); }
    scaleSelf(x = 1, y = x) { return this.multiplySelf([x, 0, 0, y, 0, 0]); }
    rotateSelf(angle = 0) { const turn = angle * Math.PI / 180, sin = Math.sin(turn), cos = Math.cos(turn); return this.multiplySelf([cos, sin, -sin, cos, 0, 0]); }
    skewXSelf(angle = 0) { return this.multiplySelf([1, 0, Math.tan(angle * Math.PI / 180), 1, 0, 0]); }
    skewYSelf(angle = 0) { return this.multiplySelf([1, Math.tan(angle * Math.PI / 180), 0, 1, 0, 0]); }
    invertSelf() { const { a, b, c, d, e, f } = this, size = a * d - b * c; return Object.assign(this, { a: d / size, b: -b / size, c: -c / size, d: a / size, e: (c * f - d * e) / size, f: (b * e - a * f) / size }); }
}
$.expose('WebKitCSSMatrix', DOMMatrix);
class PerformanceObserver { observe() {} disconnect() {} takeRecords() { return []; } }
PerformanceObserver.supportedEntryTypes = [];
show(MutationObserver, IntersectionObserver, ResizeObserver, DOMRectReadOnly, DOMRect, DOMPointReadOnly, DOMPoint, DOMMatrixReadOnly, DOMMatrix, PerformanceObserver);

// ───────── Свои элементы ─────────

const custom = new Map(), waiting = new Map();
class CustomElementRegistry {
    define(name, Kind, options) {
        if (typeof Kind !== 'function') throw new TypeError("Failed to execute 'define' on 'CustomElementRegistry': parameter 2 is not of type 'Function'.");
        if (!/^[a-z][^\sA-Z]*-[^\sA-Z]*$/.test(name)) throw new DOMException(`"${name}" is not a valid custom element name`, 'SyntaxError');
        if (custom.has(name)) throw new DOMException(`the name "${name}" has already been used with this registry`, 'NotSupportedError');
        const { connectedCallback, disconnectedCallback, attributeChangedCallback } = Kind.prototype;
        custom.set(name, { Kind, connectedCallback, disconnectedCallback, attributeChangedCallback, attributes: attributeChangedCallback ? new Set(Kind.observedAttributes ?? []) : null });
        $.define(name, Kind);
        for (const node of document.querySelectorAll(name)) upgrade(node);
        waiting.get(name)?.good(Kind);
        waiting.delete(name);
    }
    get(name) { return custom.get(name)?.Kind; }
    getName(Kind) { for (const [name, one] of custom) if (one.Kind === Kind) return name; return null; }
    whenDefined(name) {
        if (custom.has(name)) return Promise.resolve(custom.get(name).Kind);
        if (!waiting.has(name)) { const one = {}; one.promise = new Promise(good => { one.good = good; }); waiting.set(name, one); }
        return waiting.get(name).promise;
    }
    upgrade(node) { for (const one of [node, ...node.querySelectorAll('*')]) upgrade(one); }
}
show(CustomElementRegistry);
const guard = (node, run, ...args) => { if (run) try { Reflect.apply(run, node, args); } catch (error) { report(error); } };
// Элемент уже на странице, а класс для него появился только что.
function upgrade(node) {
    const about = custom.get(node.localName);
    if (!about || $.isUpgraded(node)) return;
    try { $.upgrade(node, about.Kind); } catch (error) { report(error); return; }
    if (about.attributes) for (const name of node.getAttributeNames()) attribute(node, name, null, node.getAttribute(name));
    if (node.isConnected) guard(node, about.connectedCallback);
}
function attribute(node, name, old, fresh) {
    const about = custom.get(node.localName);
    if (about?.attributes?.has(name)) guard(node, about.attributeChangedCallback, name, old, fresh, null);
}
function arrive(node) { if ($.isUpgraded(node)) guard(node, custom.get(node.localName)?.connectedCallback); else upgrade(node); }
function leave(node) { if ($.isUpgraded(node)) guard(node, custom.get(node.localName)?.disconnectedCallback); }

// ───────── Адресная строка и история ─────────

class Location {
    get href() { return $.address(); }
    set href(url) { this.assign(url); }
    get origin() { return $.url($.address(), null)[10]; }
    get ancestorOrigins() { return []; }
    assign(url) { visit(url, false); }
    replace(url) { visit(url, true); }
    reload() { $.go($.address(), true, '', false, null, '', true); }
    toString() { return $.address(); }
}
function visit(url, replace) {
    const full = $.url(`${url}`, document.baseURI);
    if (!full) throw new DOMException(`'${url}' is not a valid URL.`, 'SyntaxError');
    if (full[1] === 'javascript:') { (0, window.eval)($.unescape(full[0].slice(11))); return; }
    $.go(full[0], replace, '', false);
}
urlParts.forEach((name, at) => {
    if (!at || name === 'username' || name === 'password') return;
    Object.defineProperty(Location.prototype, name, { get() { return $.url($.address(), null)[at]; }, set(value) { visit($.urlSet($.address(), name, `${value}`)[0], false); }, configurable: true });
});
class History {
    get length() { return $.visits(); }
    get state() { return $.state(); }
    get scrollRestoration() { return $.restore() ? 'auto' : 'manual'; }
    set scrollRestoration(value) { $.restore(value !== 'manual'); }
    pushState(state, title, url) { remember(state, url, false); }
    replaceState(state, title, url) { remember(state, url, true); }
    go(count = 0) { if (count) $.travel(count | 0); else location.reload(); }
    back() { $.travel(-1); }
    forward() { $.travel(1); }
}
function remember(state, url, replace) {
    const full = url == null ? $.address() : $.url(`${url}`, document.baseURI)?.[0];
    if (!full || $.url(full, null)[10] !== location.origin) throw new DOMException(`A history state object with URL '${url}' cannot be created in a document with origin '${location.origin}'.`, 'SecurityError');
    $.remember(structuredClone(state), full, replace);
}
const location = Object.create(Location.prototype), history = Object.create(History.prototype);
show(Location, History);
// Страница сдвинулась по своей истории или сменила часть адреса после решётки.
function moved(old, fresh, state, back) {
    if (back) fire(window, 'popstate', { state }, window.PopStateEvent);
    if (old.split('#')[0] === fresh.split('#')[0] && old !== fresh) fire(window, 'hashchange', { oldURL: old, newURL: fresh }, window.HashChangeEvent);
}

// ───────── Копирование данных ─────────

function structuredClone(value, options) {
    const done = new Map();
    const copy = value => {
        if (typeof value === 'function' || typeof value === 'symbol') throw new DOMException(`${String(value)} could not be cloned.`, 'DataCloneError');
        if (typeof value !== 'object' || value === null) return value;
        if (done.has(value)) return done.get(value);
        let fresh;
        const keep = one => { done.set(value, one); return one; };
        if (Array.isArray(value)) { fresh = keep(new Array(value.length)); for (const key of Object.keys(value)) fresh[key] = copy(value[key]); return fresh; }
        if (value instanceof Date) return keep(new Date(value.getTime()));
        if (value instanceof RegExp) return keep(new RegExp(value.source, value.flags));
        if (value instanceof ArrayBuffer) return keep(value.slice(0));
        if (ArrayBuffer.isView(value)) return keep(new value.constructor(value));
        if (value instanceof Map) { fresh = keep(new Map()); for (const [key, one] of value) fresh.set(copy(key), copy(one)); return fresh; }
        if (value instanceof Set) { fresh = keep(new Set()); for (const one of value) fresh.add(copy(one)); return fresh; }
        if (value instanceof Error) { fresh = keep(new Error(value.message)); fresh.name = value.name; return fresh; }
        if (value instanceof Blob) return keep(value);
        if ($.isNode(value) || value === window) throw new DOMException('The object could not be cloned.', 'DataCloneError');
        fresh = keep({});
        for (const key of Object.keys(value)) fresh[key] = copy(value[key]);
        return fresh;
    };
    return copy(value);
}
class MessagePort extends EventTarget {
    constructor() { super(); hide(this, S, { other: null, queue: [], open: false }); }
    postMessage(data) {
        const { other } = this[S], message = structuredClone(data);
        if (other) $.task(() => { if (other[S].open) fire(other, 'message', { data: message }, MessageEvent); else other[S].queue.push(message); });
    }
    start() { if (this[S].open) return; this[S].open = true; for (const data of this[S].queue.splice(0)) $.task(() => fire(this, 'message', { data }, MessageEvent)); }
    close() { this[S].other = null; }
    get onmessage() { return handler('message').get.call(this); }
    set onmessage(run) { handler('message').set.call(this, run); this.start(); }
}
class MessageChannel {
    constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); this.port1[S].other = this.port2; this.port2[S].other = this.port1; }
}
class BroadcastChannel extends EventTarget {
    constructor(name) { super(); this.name = `${name}`; }
    postMessage() {}
    close() {}
}
listen(BroadcastChannel.prototype, ['message', 'messageerror']);
show(MessagePort, MessageChannel, BroadcastChannel);

// ───────── Обход дерева, выделение, чужие документы ─────────

const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xFFFFFFFF, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_FRAGMENT: 1024 };
class TreeWalker {
    constructor(root, what = 0xFFFFFFFF, filter = null) { this.root = root; this.whatToShow = what; this.filter = filter; this.currentNode = root; }
    #test(node) {
        if (!(this.whatToShow >>> (node.nodeType - 1) & 1)) return 3;
        return this.filter ? +(typeof this.filter === 'function' ? this.filter(node) : this.filter.acceptNode(node)) : 1;
    }
    nextNode() {
        let node = this.currentNode, skip = false;
        for (;;) {
            if (!skip && node.firstChild) node = node.firstChild;
            else { while (node && node !== this.root && !node.nextSibling) node = node.parentNode; if (!node || node === this.root) return null; node = node.nextSibling; }
            const result = this.#test(node);
            if (result === 1) return this.currentNode = node;
            skip = result === 2;
        }
    }
    previousNode() {
        let node = this.currentNode;
        while (node !== this.root) {
            let before = node.previousSibling;
            if (before) { while (before.lastChild && this.#test(before) !== 2) before = before.lastChild; node = before; } else node = node.parentNode;
            if (!node) return null;
            if (this.#test(node) === 1 && (node !== this.root || before === undefined)) return this.currentNode = node;
        }
        return null;
    }
    parentNode() { for (let node = this.currentNode; node && node !== this.root;) { node = node.parentNode; if (node && this.#test(node) === 1) return this.currentNode = node; } return null; }
    #child(first, side) {
        for (let node = this.currentNode[first]; node;) {
            const result = this.#test(node);
            if (result === 1) return this.currentNode = node;
            if (result === 3 && node[first]) { node = node[first]; continue; }
            while (node && !node[side]) { node = node.parentNode; if (!node || node === this.currentNode) return null; }
            node = node && node[side];
        }
        return null;
    }
    firstChild() { return this.#child('firstChild', 'nextSibling'); }
    lastChild() { return this.#child('lastChild', 'previousSibling'); }
    #beside(side) { for (let node = this.currentNode[side]; node; node = node[side]) if (this.#test(node) === 1) return this.currentNode = node; return null; }
    nextSibling() { return this.#beside('nextSibling'); }
    previousSibling() { return this.#beside('previousSibling'); }
}
class NodeIterator extends TreeWalker {
    #begun = false;
    nextNode() { if (!this.#begun) { this.#begun = true; if (this.whatToShow >>> (this.root.nodeType - 1) & 1) return this.root; } return super.nextNode(); }
    detach() {}
}
const indexOf = node => { let at = 0; while (node = node.previousSibling) at++; return at; };
// Что раньше на странице: место `at` внутри `node` или место `to` внутри `other`. Ответ −1, 0 или 1.
function order(node, at, other, to) {
    if (node === other) return Math.sign(at - to);
    const where = node.compareDocumentPosition(other);
    if (where & 2) return -order(other, to, node, at);
    return where & 16 && indexOf(childWith(node, other)) < at ? 1 : -1;
}
// Ребёнок `box`, внутри которого стоит `node`.
const childWith = (box, node) => { while (node.parentNode !== box) node = node.parentNode; return node; };
const isText = node => node.data !== undefined && node.nodeType !== 1;
const sizeOf = node => isText(node) ? node.length : node.childNodes.length;
const place = (node, at) => { if (!$.isNode(node)) throw new TypeError("Failed to execute on 'Range': parameter 1 is not of type 'Node'."); if (at > sizeOf(node)) throw new DOMException(`The offset ${at} is larger than the node's length (${sizeOf(node)}).`, 'IndexSizeError'); };
// Собрать в `into` то, что в `box` стоит между местами `from` и `end` (null — с самого начала, до самого конца). `take` — забрать, а не скопировать.
function gather(box, into, from, end, take) {
    let child = !from ? box.firstChild : from[0] === box ? box.childNodes[from[1]] : childWith(box, from[0]);
    const last = end?.[0] === box ? box.childNodes[end[1]] : null;
    while (child && child !== last) {
        const next = child.nextSibling, one = from && from[0] !== box && child.contains(from[0]) ? from : null, two = end && end[0] !== box && child.contains(end[0]) ? end : null;
        if (!one && !two) into.append(take ? child : child.cloneNode(true));
        else {
            const copy = child.cloneNode(false);
            into.append(copy);
            if (isText(child)) {
                const at = one ? one[1] : 0, to = two ? two[1] : child.length;
                copy.data = child.data.slice(at, to);
                if (take) child.deleteData(at, to - at);
            } else gather(child, copy, one, two, take);
        }
        if (two) break;
        child = next;
    }
}
class Range {
    constructor() { this.startContainer = this.endContainer = document; this.startOffset = this.endOffset = 0; }
    get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
    get commonAncestorContainer() { let node = this.startContainer; while (!node.contains(this.endContainer)) node = node.parentNode; return node; }
    setStart(node, at) { at >>>= 0; place(node, at); this.startContainer = node; this.startOffset = at; if (node.getRootNode() !== this.endContainer.getRootNode() || order(node, at, this.endContainer, this.endOffset) > 0) this.collapse(true); }
    setEnd(node, at) { at >>>= 0; place(node, at); this.endContainer = node; this.endOffset = at; if (node.getRootNode() !== this.startContainer.getRootNode() || order(this.startContainer, this.startOffset, node, at) > 0) this.collapse(false); }
    setStartBefore(node) { this.setStart(node.parentNode, indexOf(node)); }
    setStartAfter(node) { this.setStart(node.parentNode, indexOf(node) + 1); }
    setEndBefore(node) { this.setEnd(node.parentNode, indexOf(node)); }
    setEndAfter(node) { this.setEnd(node.parentNode, indexOf(node) + 1); }
    selectNode(node) { this.endContainer = this.startContainer = node.parentNode; this.startOffset = indexOf(node); this.endOffset = this.startOffset + 1; }
    selectNodeContents(node) { this.endContainer = this.startContainer = node; this.startOffset = 0; this.endOffset = sizeOf(node); }
    collapse(start) { if (start) { this.endContainer = this.startContainer; this.endOffset = this.startOffset; } else { this.startContainer = this.endContainer; this.startOffset = this.endOffset; } }
    compareBoundaryPoints(how, other) {
        const mine = how === 0 || how === 3 ? [this.startContainer, this.startOffset] : [this.endContainer, this.endOffset];
        return order(...mine, ...(how === 0 || how === 1 ? [other.startContainer, other.startOffset] : [other.endContainer, other.endOffset]));
    }
    comparePoint(node, at) { return order(node, at, this.startContainer, this.startOffset) < 0 ? -1 : order(node, at, this.endContainer, this.endOffset) > 0 ? 1 : 0; }
    isPointInRange(node, at) { return node.getRootNode() === this.startContainer.getRootNode() && this.comparePoint(node, at) === 0; }
    intersectsNode(node) { const box = node.parentNode; if (!box) return true; const at = indexOf(node); return order(box, at, this.endContainer, this.endOffset) < 0 && order(box, at + 1, this.startContainer, this.startOffset) > 0; }
    cloneRange() { return Object.assign(new Range(), this); }
    detach() {}
    #cut(take) {
        const all = document.createDocumentFragment(), { startContainer: from, startOffset: at, endContainer: end, endOffset: to } = this;
        if (this.collapsed) return all;
        if (from === end && isText(from)) {
            const copy = from.cloneNode();
            copy.data = from.data.slice(at, to);
            all.append(copy);
            if (take) from.deleteData(at, to - at);
        } else {
            const top = this.commonAncestorContainer;
            // Куда встанет граница, когда всё между ней и концом исчезнет.
            const rest = from.contains(end) ? [from, at] : [top, indexOf(childWith(top, from)) + 1];
            gather(top, all, [from, at], [end, to], take);
            if (take) [this.startContainer, this.startOffset] = rest;
        }
        if (take) this.collapse(true);
        return all;
    }
    deleteContents() { this.#cut(true); }
    extractContents() { return this.#cut(true); }
    cloneContents() { return this.#cut(false); }
    toString() { return this.#cut(false).textContent; }
    insertNode(node) { const { startContainer: box, startOffset: at } = this; if (isText(box)) box.parentNode.insertBefore(node, box.splitText(at)); else box.insertBefore(node, box.childNodes[at] ?? null); if (this.collapsed) this.setEndAfter(node); }
    surroundContents(node) { const all = this.extractContents(); node.replaceChildren(); this.insertNode(node); node.append(all); this.selectNode(node); }
    createContextualFragment(text) { const box = document.createElement('template'); box.innerHTML = text; return box.content; }
    getBoundingClientRect() { const node = this.startContainer.nodeType === 1 ? this.startContainer : this.startContainer.parentElement; return node ? node.getBoundingClientRect() : rectOf(0, 0, 0, 0); }
    getClientRects() { return [this.getBoundingClientRect()]; }
}
constants(Range, 'START_TO_START START_TO_END END_TO_END END_TO_START');
class Selection {
    constructor() { hide(this, S, []); }
    get rangeCount() { return this[S].length; }
    get isCollapsed() { return !this[S][0] || this[S][0].collapsed; }
    get type() { return !this[S][0] ? 'None' : this.isCollapsed ? 'Caret' : 'Range'; }
    get direction() { return this.isCollapsed ? 'none' : 'forward'; }
    get anchorNode() { return this[S][0]?.startContainer ?? null; }
    get anchorOffset() { return this[S][0]?.startOffset ?? 0; }
    get focusNode() { return this[S][0]?.endContainer ?? null; }
    get focusOffset() { return this[S][0]?.endOffset ?? 0; }
    getRangeAt(at) { if (!this[S][at]) throw new DOMException(`${at} is not a valid index.`, 'IndexSizeError'); return this[S][at]; }
    getComposedRanges() { return this[S].slice(); }
    addRange(range) { if (!this[S].length) this[S].push(range); }
    removeAllRanges() { this[S].length = 0; }
    empty() { this.removeAllRanges(); }
    removeRange(range) { if (this[S][0] === range) this.removeAllRanges(); }
    collapse(node, at = 0) { this.removeAllRanges(); if (node) { const range = new Range(); range.setStart(node, at); range.collapse(true); this.addRange(range); } }
    setPosition(node, at) { this.collapse(node, at); }
    collapseToStart() { this.getRangeAt(0).collapse(true); }
    collapseToEnd() { this.getRangeAt(0).collapse(false); }
    extend(node, at = 0) { const { startContainer, startOffset } = this.getRangeAt(0); this.setBaseAndExtent(startContainer, startOffset, node, at); }
    setBaseAndExtent(node, at, end, to) { this.removeAllRanges(); const range = new Range(), back = order(node, at, end, to) > 0; range.setStart(...(back ? [end, to] : [node, at])); range.setEnd(...(back ? [node, at] : [end, to])); this.addRange(range); }
    selectAllChildren(node) { this.removeAllRanges(); const range = new Range(); range.selectNodeContents(node); this.addRange(range); }
    containsNode(node, part = false) { const range = this[S][0]; if (!range) return false; const box = node.parentNode, at = indexOf(node); return part ? range.intersectsNode(node) : !!box && range.comparePoint(box, at) === 0 && range.comparePoint(box, at + 1) === 0; }
    deleteFromDocument() { this[S][0]?.deleteContents(); }
    modify() {}
    toString() { return this[S].join(''); }
}
const readAs = (text, type) => /^text\/html\b/i.test(type) || !/\bxml\b/i.test(type) ? $.parse(text) : $.parseXml(text, `${type}`.split(';')[0].trim().toLowerCase());
class DOMParser { parseFromString(text, type) { return readAs(`${text}`, `${type}`); } }
class XMLSerializer { serializeToString(node) { if (!$.isNode(node)) throw new TypeError("Failed to execute 'serializeToString' on 'XMLSerializer': parameter 1 is not of type 'Node'."); return $.xmlText(node); } }
class DOMImplementation {
    createHTMLDocument(title) { return $.parse(`<!DOCTYPE html><html><head>${title === undefined ? '' : '<title></title>'}</head><body></body></html>`, title); }
    createDocument() { return $.parse(''); }
    hasFeature() { return true; }
}
hide(window, 'NodeFilter', NodeFilter);
show(TreeWalker, NodeIterator, Range, Selection, DOMParser, XMLSerializer, DOMImplementation);
const selection = new Selection(), implementation = new DOMImplementation();

// ───────── Таблицы стилей ─────────

const textOf = state => state.rules ? state.rules.join('\n') : state.text;
// Таблицы, которые дереву отдали программы. Список можно менять и на месте: `document.adoptedStyleSheets.push(sheet)`.
function adopt(tree, list) {
    const sheets = [...list], tell = () => $.adopt(tree, sheets.filter(Boolean).map(sheet => sheet[S].number ??= $.makeSheet(textOf(sheet[S]), -1)).join());
    if (sheets.some(sheet => !(sheet instanceof CSSStyleSheet))) throw new TypeError("Failed to convert value to 'CSSStyleSheet'.");
    (tree[S] || hide(tree, S, {})).adopted = new Proxy(sheets, { set(to, key, value) { to[key] = value; tell(); return true; }, deleteProperty(to, key) { delete to[key]; tell(); return true; } });
    tell();
}
const adopted = { get adoptedStyleSheets() { if (!this[S]?.adopted) adopt(this, []); return this[S].adopted; }, set adoptedStyleSheets(list) { adopt(this, list); } };
class CSSStyleSheet {
    constructor(node) { hide(this, S, { node: $.isNode(node) ? node : null, rules: null, text: '', number: undefined }); this.disabled = false; }
    get ownerNode() { return this[S].node; }
    get href() { return this[S].node?.href || null; }
    get type() { return 'text/css'; }
    get media() { return { mediaText: this[S].node?.media ?? '', length: 0 }; }
    get cssRules() {
        const state = this[S];
        const node = state.node, link = node?.localName === 'link';
        // Таблицу чужого сайта применить можно, а читать — нет, если он сам этого не разрешил.
        if (link && !node.hasAttribute('crossorigin') && $.url(node.href, null)?.[10] !== location.origin) throw new DOMException("Cannot access rules", 'SecurityError');
        state.rules ??= $.rules(link ? $.sheetSource(node) ?? '' : node ? node.textContent : state.text);
        return Object.assign(state.rules.map(cssText => new CSSRule(cssText, this)), { item(at) { return this[at] ?? null; } });
    }
    get rules() { return this.cssRules; }
    #save() {
        const state = this[S];
        if (state.node) $.sheetText(state.node, state.rules.join('\n')); else if (state.number !== undefined) $.makeSheet(textOf(state), state.number);
    }
    insertRule(text, at = 0) { this.cssRules; this[S].rules.splice(at, 0, `${text}`); this.#save(); return at; }
    deleteRule(at) { this.cssRules; this[S].rules.splice(at, 1); this.#save(); }
    addRule(name, text, at) { this.insertRule(`${name}{${text}}`, at ?? this.cssRules.length); return -1; }
    removeRule(at = 0) { this.deleteRule(at); }
    replaceSync(text) { const state = this[S]; state.text = `${text}`; state.rules = state.node ? $.rules(state.text) : null; this.#save(); }
    async replace(text) { this.replaceSync(text); return this; }
}
class CSSRule {
    constructor(cssText, sheet) { this.cssText = cssText; hide(this, S, sheet); }
    get parentStyleSheet() { return this[S]; }
    get type() { return /^@media/i.test(this.cssText) ? 4 : /^@font-face/i.test(this.cssText) ? 5 : /^@(-webkit-)?keyframes/i.test(this.cssText) ? 7 : 1; }
    get selectorText() { return this.cssText.slice(0, this.cssText.indexOf('{')).trim(); }
    get style() { const node = document.createElement('i'); node.setAttribute('style', this.cssText.slice(this.cssText.indexOf('{') + 1, this.cssText.lastIndexOf('}'))); return node.style; }
}
show(CSSStyleSheet, CSSRule);
const sheetOf = node => node.isConnected ? (node[S] || hide(node, S, {})).sheet ??= new CSSStyleSheet(node) : null;
extend('Document', adopted);
extend('ShadowRoot', adopted);
extend('HTMLStyleElement', { get sheet() { return sheetOf(this); }, get disabled() { return false; }, set disabled(value) { this.media = value ? 'not all' : ''; } });
extend('HTMLLinkElement', { get sheet() { return /stylesheet/i.test(this.rel) ? sheetOf(this) : null; }, get relList() { return $.tokens(this, 'rel'); }, get disabled() { return this.hasAttribute('disabled'); }, set disabled(value) { this.toggleAttribute('disabled', !!value); } });
extend('HTMLAnchorElement', { get relList() { return $.tokens(this, 'rel'); } });
hide(window, 'CSS', {
    supports(name, value) { return value === undefined ? $.supports(`${name}`) : $.supportsValue(`${name}`, `${value}`); },
    escape(text) { return `${text}`.replace(/[\0-\x1f\x7f]|^-?\d|^-$|[^\x80-\uffff\w-]/g, (one, at) => one === '\0' ? '\ufffd' : /^(-?)(\d)$/.test(one) ? one.replace(/\d/, digit => `\\${digit.charCodeAt(0).toString(16)} `) : one < ' ' || one === '\x7f' ? `\\${one.charCodeAt(0).toString(16)} ` : `\\${one}`); },
});

// ───────── Мелочи у элементов ─────────

// ---- Движение: element.animate() ----
// Кадры задают значения свойств в начале, в конце и, может быть, посередине. Пока анимация идёт, перед каждым кадром экрана считаем, какими
// свойства должны быть сейчас, и отдаём их стилям элемента одной строкой CSS: `$.moving`. Кончилась — строку убираем, если не просили оставить.

// Как быстро идти в каждый миг: из доли времени — доля пути.
const bend = (x1, y1, x2, y2) => part => {
    if (part <= 0 || part >= 1) return part <= 0 ? 0 : 1;
    const at = (a, b, t) => 3 * a * t * (1 - t) * (1 - t) + 3 * b * t * t * (1 - t) + t * t * t;
    let low = 0, high = 1, t = part;
    for (let step = 0; step < 20; step++) { at(x1, x2, t) < part ? low = t : high = t; t = (low + high) / 2; }
    return at(y1, y2, t);
};
const PACES = { linear: part => part, ease: bend(.25, .1, .25, 1), 'ease-in': bend(.42, 0, 1, 1), 'ease-out': bend(0, 0, .58, 1), 'ease-in-out': bend(.42, 0, .58, 1), 'step-start': () => 1, 'step-end': part => part < 1 ? 0 : 1 };
const paceOf = text => {
    text = `${text ?? 'linear'}`.trim();
    if (PACES[text]) return PACES[text];
    const numbers = (text.match(/-?[\d.]+/g) || []).map(Number);
    if (text.startsWith('cubic-bezier') && numbers.length === 4) return PACES[text] = bend(...numbers);
    if (text.startsWith('steps') && numbers[0] > 0) {
        const early = /start/.test(text), count = numbers[0];
        return part => part >= 1 ? 1 : Math.floor(part * count + (early ? 1 : 0)) / count;
    }
    return PACES.linear;
};
const NUMBER = /-?(?:\d+\.?\d*|\.\d+)(?:e-?\d+)?/g;
const wide = text => {
    if (text === 'transparent') return 'rgba(0, 0, 0, 0)';
    const hex = /^#([\da-f]{3,8})$/i.exec(text)?.[1];
    if (hex) {
        const all = hex.length < 6 ? [...hex].map(one => one + one).join('') : hex, at = place => parseInt(all.slice(place, place + 2), 16);
        return `rgba(${at(0)}, ${at(2)}, ${at(4)}, ${all.length > 6 ? at(6) / 255 : 1})`;
    }
    return /^rgb\(/.test(text) ? text.replace(/^rgb\((.*)\)$/, 'rgba($1, 1)') : text;
};
// Значение между двумя. Складываем по числам, если слова вокруг них одинаковы: `translateX(0px)` и `translateX(40px)`. Иначе на полпути — скачок.
const between = (from, to, part) => {
    if (from === to || part === 0) return from;
    if (part === 1) return to;
    [from, to] = [wide(from), wide(to)];
    // `none` и `0` — это тот же вид, что у другого конца, только с нулями; у размера «ничего» — единица.
    const nothing = text => text === 'none' || /^-?0$/.test(text);
    const empty = other => other.replace(/([a-z]*)\(([^()]*)\)/gi, (_, name, inside) => `${name}(${inside.replace(NUMBER, name.startsWith('scale') ? '1' : '0')})`);
    if (nothing(from) && !nothing(to)) from = /\(/.test(to) ? empty(to) : to.replace(NUMBER, '0');
    if (nothing(to) && !nothing(from)) to = /\(/.test(from) ? empty(from) : from.replace(NUMBER, '0');
    const [a, b] = [from.match(NUMBER) || [], to.match(NUMBER) || []];
    if (a.length !== b.length || !a.length || from.replace(NUMBER, '#') !== to.replace(NUMBER, '#')) return part < .5 ? from : to;
    let at = 0;
    return to.replace(NUMBER, () => { const start = +a[at], end = +b[at++]; return `${+(start + (end - start) * part).toFixed(4)}`; });
};
const dashed = name => name === 'cssFloat' ? 'float' : name.startsWith('--') ? name : name.replace(/[A-Z]/g, letter => '-' + letter.toLowerCase()).replace(/^(webkit|moz|ms)-/, '-$1-');
const NOT_STYLE = new Set(['offset', 'easing', 'composite', 'computedOffset']);
const framesOf = frames => {
    if (frames == null) return [];
    let list;
    if (typeof frames[Symbol.iterator] === 'function') list = [...frames].map(frame => ({ ...frame }));
    else {
        // Другая запись: у каждого свойства — список значений.
        const places = [frames.offset ?? []].flat(), paces = [frames.easing ?? []].flat();
        const found = new Map();
        for (const name of Object.keys(frames)) {
            if (NOT_STYLE.has(name)) continue;
            const values = [frames[name]].flat();
            values.forEach((value, at) => {
                const place = places[at] ?? (values.length === 1 ? 1 : at / (values.length - 1));
                if (!found.has(place)) found.set(place, { offset: place });
                found.get(place)[name] = value;
            });
        }
        list = [...found.values()].sort((a, b) => a.offset - b.offset);
        if (paces.length) list.forEach((frame, at) => { frame.easing = paces[at % paces.length]; });
    }
    // Кадры без места стоят на равных расстояниях между теми, у кого оно есть.
    if (list.length && list.at(-1).offset == null) list.at(-1).offset = 1;
    if (list.length > 1 && list[0].offset == null) list[0].offset = 0;
    for (let at = 1; at < list.length; at++) {
        if (list[at].offset != null) continue;
        let next = at;
        while (list[next].offset == null) next++;
        const start = list[at - 1].offset, step = (list[next].offset - start) / (next - at + 1);
        for (let one = at; one < next; one++) list[one].offset = start + step * (one - at + 1);
    }
    return list;
};
class KeyframeEffect {
    constructor(target, frames, options) {
        const given = typeof options === 'number' ? { duration: options } : { ...options };
        this.target = target; this.composite = given.composite ?? 'replace'; this.pseudoElement = given.pseudoElement ?? null;
        hide(this, S, { timing: { delay: 0, endDelay: 0, fill: 'auto', iterationStart: 0, iterations: 1, duration: 'auto', direction: 'normal', easing: 'linear', ...given }, frames: framesOf(frames), tracks: null });
        if (this[S].timing.iterations < 0 || Number.isNaN(+this[S].timing.iterations)) throw new TypeError('iterations must be a non-negative number');
    }
    getKeyframes() { return this[S].frames.map(frame => ({ easing: 'linear', composite: 'auto', ...frame, computedOffset: frame.offset })); }
    setKeyframes(frames) { this[S].frames = framesOf(frames); this[S].tracks = null; }
    getTiming() { return { ...this[S].timing }; }
    updateTiming(more) { Object.assign(this[S].timing, more); }
    getComputedTiming() {
        const timing = this[S].timing, duration = +timing.duration || 0, active = duration * timing.iterations || 0;
        return { ...timing, fill: timing.fill === 'auto' ? 'none' : timing.fill, duration, activeDuration: active, endTime: Math.max(0, timing.delay + active + timing.endDelay) };
    }
}
// Дорожка у каждого свойства своя: значения и их места. Чего автор не назвал — первого или последнего, — то берётся у элемента.
const tracksOf = effect => {
    const state = effect[S];
    if (state.tracks) return state.tracks;
    const tracks = new Map();
    for (const frame of state.frames) for (const name of Object.keys(frame)) {
        if (NOT_STYLE.has(name) || frame[name] == null) continue;
        const key = dashed(name);
        if (!tracks.has(key)) tracks.set(key, []);
        tracks.get(key).push({ at: frame.offset, value: `${frame[name]}`.trim(), pace: paceOf(frame.easing) });
    }
    let own;
    for (const [name, track] of tracks) {
        const value = () => (own ||= window.getComputedStyle(effect.target)).getPropertyValue(name);
        if (track[0].at > 0) track.unshift({ at: 0, value: value(), pace: PACES.linear });
        if (track.at(-1).at < 1) track.push({ at: 1, value: value(), pace: PACES.linear });
    }
    return state.tracks = tracks;
};
const animations = new Map(); // элемент → его анимации, которые ещё что-то меняют
let ticking = false;
const styleOf = (animation, into) => {
    const effect = animation.effect, time = animation.currentTime;
    if (!effect || time === null) return false;
    const timing = effect.getComputedTiming(), before = time < timing.delay, after = time >= timing.delay + timing.activeDuration;
    if (before && !/both|backwards/.test(timing.fill) || after && !/both|forwards/.test(timing.fill)) return before;
    const run = Math.min(Math.max(time - timing.delay, 0), timing.activeDuration);
    let whole = (timing.duration ? run / timing.duration : after ? timing.iterations : 0) + timing.iterationStart;
    let turn = Math.floor(whole), part = whole - turn;
    if (after && part === 0 && whole > 0) { part = 1; turn--; }
    const odd = turn % 2 !== 0;
    if (timing.direction === 'reverse' || timing.direction === (odd ? 'alternate' : 'alternate-reverse')) part = 1 - part;
    part = paceOf(timing.easing)(part);
    for (const [name, track] of tracksOf(effect)) {
        let next = track.findIndex(frame => frame.at > part);
        if (next < 1) next = next < 0 ? track.length - 1 : 1;
        const from = track[next - 1], to = track[next], span = to.at - from.at;
        into.set(name, between(from.value, to.value, span ? from.pace((part - from.at) / span) : 1));
    }
    return true;
};
const pose = target => {
    const values = new Map(), list = animations.get(target) || [];
    const left = list.filter(animation => styleOf(animation, values) || animation.playState !== 'finished');
    left.length ? animations.set(target, left) : animations.delete(target);
    $.moving(target, [...values].map(([name, value]) => `${name}:${value}`).join(';'));
};
const tick = () => {
    ticking = false;
    for (const [target, list] of [...animations]) {
        if (!list.some(animation => animation.playState === 'running')) continue;
        for (const animation of list) if (animation.playState === 'running') { go(animation); settle(animation); }
        pose(target);
    }
    tock();
};
const tock = () => {
    if (!ticking && [...animations.values()].some(list => list.some(animation => animation.playState === 'running'))) { ticking = true; $.nextFrame(tick); }
};
// Часы анимации идут с первого кадра экрана, а не с вызова `animate()`: долгий счёт перед кадром не должен съесть её начало.
const go = animation => {
    const state = animation[S];
    if (state.waits) { state.waits = false; state.since = $.now() - state.held / (state.rate || 1); state.held = null; }
};
// Дошла ли до конца. Если да — сказать об этом тем, кто ждёт.
const settle = animation => {
    const state = animation[S], end = animation.effect?.getComputedTiming().endTime ?? 0, time = animation.currentTime;
    if (state.play !== 'running' || (animation.playbackRate > 0 ? time < end : time > 0)) return;
    state.held = animation.playbackRate > 0 ? end : 0;
    state.play = 'finished'; state.waits = false;
    $.task(() => {
        if (state.play !== 'finished') return;
        state.good(animation);
        fire(animation, 'finish', { currentTime: state.held, timelineTime: $.now() }, AnimationPlaybackEvent);
    });
};
class AnimationPlaybackEvent extends Event {
    constructor(type, init) { super(type, init); this.currentTime = init?.currentTime ?? null; this.timelineTime = init?.timelineTime ?? null; }
}
class Animation extends EventTarget {
    constructor(effect = null) {
        super();
        this.id = ''; this.effect = effect; this.timeline = document.timeline; this.replaceState = 'active';
        hide(this, S, { play: 'idle', held: null, since: 0, rate: 1, waits: false });
        promise(this);
    }
    get finished() { return this[S].finished; }
    get ready() { return Promise.resolve(this); }
    get playState() { return this[S].play; }
    get pending() { return this[S].waits; }
    get playbackRate() { return this[S].rate; }
    set playbackRate(rate) { const time = this.currentTime; this[S].rate = +rate; if (time !== null) this.currentTime = time; }
    get startTime() { return this[S].play === 'running' && !this[S].waits ? this[S].since : null; }
    set startTime(time) { if (time !== null) { this[S].since = +time; this[S].held = null; this[S].waits = false; this[S].play = 'running'; join(this); } }
    get currentTime() { const state = this[S]; return state.held ?? (state.play === 'idle' ? null : ($.now() - state.since) * state.rate); }
    set currentTime(time) {
        const state = this[S];
        if (time === null) return;
        if (state.play === 'running' && !state.waits) state.since = $.now() - time / (state.rate || 1); else state.held = +time;
        if (state.play === 'idle') state.play = 'paused';
        join(this);
    }
    play() {
        const state = this[S], end = this.effect?.getComputedTiming().endTime ?? 0;
        let time = this.currentTime ?? (state.rate < 0 ? end : 0);
        if (state.rate > 0 && time >= end) time = 0;
        if (state.rate < 0 && time <= 0) time = end;
        if (state.play === 'finished') promise(this);
        state.held = time; state.waits = true; state.play = 'running';
        join(this);
    }
    pause() { const state = this[S]; if (state.play === 'paused') return; state.held = this.currentTime ?? 0; state.waits = false; state.play = 'paused'; join(this); }
    reverse() { this.playbackRate = -this.playbackRate; this.play(); }
    updatePlaybackRate(rate) { this.playbackRate = rate; }
    finish() {
        const state = this[S], end = this.effect?.getComputedTiming().endTime ?? 0;
        if (end === Infinity) throw new DOMException('Cannot finish Animation with an infinite target effect end.', 'InvalidStateError');
        if (state.play === 'finished') return;
        state.play = 'running'; state.waits = false; state.held = state.rate < 0 ? 0 : end;
        settle(this); join(this);
    }
    cancel() {
        const state = this[S];
        if (state.play === 'idle') return;
        const done = state.play === 'finished';
        state.play = 'idle'; state.held = null; state.waits = false;
        const target = this.effect?.target, list = animations.get(target);
        if (list) { animations.set(target, list.filter(one => one !== this)); pose(target); }
        if (!done) state.bad(new DOMException('The user aborted a request.', 'AbortError'));
        promise(this);
        $.task(() => fire(this, 'cancel', { currentTime: null, timelineTime: $.now() }, AnimationPlaybackEvent));
    }
    commitStyles() { const values = new Map(), target = this.effect?.target; if (!target) return; styleOf(this, values); for (const [name, value] of values) target.style.setProperty(name, value); }
    persist() { this.replaceState = 'persisted'; }
}
const promise = animation => {
    const state = animation[S];
    state.finished = new Promise((good, bad) => { state.good = good; state.bad = bad; });
    state.finished.catch(() => {}); // отменённой анимации могли и не ждать
};
const join = animation => {
    const target = animation.effect?.target;
    if (!target) return;
    const list = animations.get(target) || [];
    if (!list.includes(animation)) animations.set(target, [...list, animation]);
    settle(animation);
    pose(target); // уже сейчас: спросят размер — ответ должен быть из первого кадра
    tock();
};
listen(Animation.prototype, ['finish', 'cancel', 'remove']);
show(Animation, KeyframeEffect, AnimationPlaybackEvent);
extend('Element', {
    animate(frames, options) {
        const animation = new Animation(new KeyframeEffect(this, frames, options));
        if (typeof options === 'object' && options?.id) animation.id = `${options.id}`;
        animation.play();
        return animation;
    },
    getAnimations() { return [...animations.get(this) || []]; },
    requestFullscreen() { return Promise.reject(new TypeError('Fullscreen request denied')); },
    setPointerCapture() {}, releasePointerCapture() {}, hasPointerCapture() { return false; },
    get part() { return $.tokens(this, 'part'); },
    get assignedSlot() { return slotOf(this); },
    get ariaLabel() { return this.getAttribute('aria-label'); },
    set ariaLabel(value) { this.setAttribute('aria-label', value); },
    get role() { return this.getAttribute('role'); },
    set role(value) { this.setAttribute('role', value); },
    checkVisibility() { return !!$.rect(this); },
});
// Дети элемента с внутренним деревом показаны в его `<slot>`: каждый — в первом слоте со своим именем.
const firstSlot = (root, name) => [...root.querySelectorAll('slot')].find(slot => slot.name === name) ?? null;
const slotOf = node => { const root = node.parentNode?.shadowRoot; return root ? firstSlot(root, node.slot || '') : null; };
extend('Text', { get assignedSlot() { return slotOf(this); } });
extend('HTMLSlotElement', {
    assignedNodes(options) {
        const root = this.getRootNode(), host = root.host;
        const own = host && firstSlot(root, this.name) === this ? [...host.childNodes].filter(node => (node.nodeType === 1 || node.nodeType === 3) && (node.slot || '') === this.name) : [];
        if (!options?.flatten) return own;
        return (own.length ? own : [...this.childNodes]).flatMap(node => node.localName === 'slot' && node.getRootNode().host ? node.assignedNodes(options) : [node]);
    },
    assignedElements(options) { return this.assignedNodes(options).filter(node => node.nodeType === 1); },
});
extend('SVGElement', { get ownerSVGElement() { return this.parentNode?.closest?.('svg') ?? null; }, get className() { return { baseVal: this.getAttribute('class') ?? '', animVal: this.getAttribute('class') ?? '' }; } });
extend('SVGSVGElement', { createSVGRect() { return new DOMRect(); }, createSVGPoint() { return new DOMPoint(); }, createSVGMatrix() { return new DOMMatrix(); }, getElementById(id) { return this.querySelector(`#${window.CSS.escape(id)}`); }, pauseAnimations() {}, unpauseAnimations() {}, animationsPaused() { return false; }, getCurrentTime() { return performance.now() / 1000; }, setCurrentTime() {} });
extend('SVGGraphicsElement', { getBBox() { const [x, y, width, height] = $.rect(this) ?? [0, 0, 0, 0]; return rectOf(x, y, width, height); }, getTotalLength() { return 0; }, getScreenCTM() { return null; } });
extend('HTMLImageElement', {
    decode() {
        return new Promise((good, bad) => $.decodeImage(this, good,
            () => bad(new DOMException('The source image cannot be decoded.', 'EncodingError'))));
    }
});
extend('HTMLCanvasElement', { getContext() { return null; }, toDataURL() { return 'data:,'; }, toBlob(run) { $.task(() => run(null)); }, get width() { return +this.getAttribute('width') || 300; }, set width(value) { this.setAttribute('width', value); }, get height() { return +this.getAttribute('height') || 150; }, set height(value) { this.setAttribute('height', value); } });
extend('HTMLMediaElement', {
    play() { return Promise.reject(new DOMException('The element has no supported sources.', 'NotSupportedError')); },
    pause() {}, load() {}, canPlayType() { return ''; }, fastSeek() {},
    get paused() { return true; }, get ended() { return false; }, get readyState() { return 0; }, get networkState() { return 0; }, get duration() { return NaN; }, get error() { return null; }, get currentSrc() { return this.src; },
    get buffered() { return { length: 0 }; }, get seeking() { return false; },
    get currentTime() { return 0; }, set currentTime(value) {}, get volume() { return this[S]?.volume ?? 1; }, set volume(value) { (this[S] || hide(this, S, {})).volume = +value; }, get muted() { return !!this[S]?.muted; }, set muted(value) { (this[S] || hide(this, S, {})).muted = !!value; },
    get playbackRate() { return 1; }, set playbackRate(value) {},
});
extend('HTMLIFrameElement', { get contentWindow() { return null; }, get contentDocument() { return null; } });
extend('HTMLDialogElement', {
    get returnValue() { return this[S]?.result ?? ''; },
    set returnValue(value) { (this[S] || hide(this, S, {})).result = `${value}`; },
    show() { this.open = true; },
    showModal() {
        if (this.open) { if ($.raise(this)) return; throw new DOMException("Failed to execute 'showModal' on 'HTMLDialogElement': The element already has an 'open' attribute, and therefore cannot be opened modally.", 'InvalidStateError'); }
        if (!this.isConnected) throw new DOMException("Failed to execute 'showModal' on 'HTMLDialogElement': The element is not in a Document.", 'InvalidStateError');
        this.open = true;
        $.raise(this, true);
        this.querySelector('[autofocus],button,input,select,textarea,a[href]')?.focus();
    },
    requestClose(result) { if (this.open && fire(this, 'cancel', { cancelable: true })) this.close(result); },
    close(result) { if (!this.open) return; this.open = false; $.raise(this, false); if (result !== undefined) this.returnValue = result; $.task(() => fire(this, 'close')); },
});
extend('HTMLProgressElement', { get value() { return +this.getAttribute('value') || 0; }, set value(number) { this.setAttribute('value', number); }, get max() { return +this.getAttribute('max') || 1; }, set max(number) { this.setAttribute('max', number); }, get position() { return this.hasAttribute('value') ? this.value / this.max : -1; } });
extend('HTMLMeterElement', { get value() { return +this.getAttribute('value') || 0; }, set value(number) { this.setAttribute('value', number); }, get max() { return +(this.getAttribute('max') ?? 1); }, get min() { return +(this.getAttribute('min') ?? 0); } });
extend('HTMLFieldSetElement', { get elements() { return this.querySelectorAll('input,select,textarea,button,output,fieldset,object'); } });
extend('HTMLOutputElement', { get value() { return this.textContent; }, set value(text) { this.textContent = text; } });
extend('HTMLDataListElement', { get options() { return this.querySelectorAll('option'); } });
const rowsOf = (node, tags) => [...node.children].filter(child => tags.includes(child.localName));
extend('HTMLTableElement', {
    get rows() { return ['thead', 'tbody', 'tfoot'].flatMap(tag => rowsOf(this, tag === 'tbody' ? ['tbody', 'tr'] : [tag]).flatMap(one => one.localName === 'tr' ? [one] : rowsOf(one, ['tr']))); },
    get tBodies() { return rowsOf(this, ['tbody']); },
    get tHead() { return rowsOf(this, ['thead'])[0] ?? null; },
    get tFoot() { return rowsOf(this, ['tfoot'])[0] ?? null; },
    get caption() { return rowsOf(this, ['caption'])[0] ?? null; },
    createTBody() { return this.appendChild(document.createElement('tbody')); },
    createTHead() { return this.tHead ?? this.insertBefore(document.createElement('thead'), this.firstChild); },
    insertRow(at = -1) { const box = this.tBodies[0] ?? this.createTBody(); return box.insertBefore(document.createElement('tr'), at < 0 ? null : this.rows[at] ?? null); },
    deleteRow(at) { const { rows } = this; rows[at < 0 ? rows.length - 1 : at]?.remove(); },
});
extend('HTMLTableSectionElement', { get rows() { return rowsOf(this, ['tr']); }, insertRow(at = -1) { return this.insertBefore(document.createElement('tr'), at < 0 ? null : this.rows[at] ?? null); }, deleteRow(at) { const { rows } = this; rows[at < 0 ? rows.length - 1 : at]?.remove(); } });
extend('HTMLTableRowElement', { get cells() { return rowsOf(this, ['td', 'th']); }, get rowIndex() { return this.closest('table')?.rows.indexOf(this) ?? -1; }, get sectionRowIndex() { return rowsOf(this.parentNode, ['tr']).indexOf(this); }, insertCell(at = -1) { return this.insertBefore(document.createElement('td'), at < 0 ? null : this.cells[at] ?? null); }, deleteCell(at) { const { cells } = this; cells[at < 0 ? cells.length - 1 : at]?.remove(); } });
extend('HTMLTableCellElement', { get cellIndex() { return this.parentNode ? this.parentNode.cells.indexOf(this) : -1; } });
function Image(width, height) {
    const image = document.createElement('img');
    if (width !== undefined) image.width = width;
    if (height !== undefined) image.height = height;
    return image;
}
function Option(text = '', value, chosen, selected) {
    const option = document.createElement('option');
    if (text !== '') option.textContent = text;
    if (value !== undefined) option.value = value;
    if (chosen) option.defaultSelected = true;
    option.selected = !!selected;
    return option;
}
function Audio(url) { const audio = document.createElement('audio'); if (url !== undefined) audio.src = url; return audio; }
Image.prototype = window.HTMLImageElement.prototype;
Option.prototype = window.HTMLOptionElement.prototype;
Audio.prototype = window.HTMLAudioElement.prototype;

// ───────── Редкое, но сайты об этом спрашивают ─────────

extend('Node', { isDefaultNamespace(address) { return (address || null) === this.lookupNamespaceURI(null); }, lookupNamespaceURI(prefix) { const node = this.nodeType === 1 ? this : this.documentElement ?? this.parentElement; if (!prefix) return node?.namespaceURI ?? null; for (let one = node; one; one = one.parentElement) if (one.hasAttribute(`xmlns:${prefix}`)) return one.getAttribute(`xmlns:${prefix}`); return null; }, lookupPrefix() { return null; } });
extend('Element', {
    getHTML() { return this.innerHTML; },
    setHTMLUnsafe(text) { this.innerHTML = text; },
    getAttributeNodeNS(space, name) { return this.getAttributeNode(name); },
    setAttributeNode(one) { const old = this.getAttributeNode(one.name); this.setAttribute(one.name, one.value); return old; },
    setAttributeNodeNS(one) { return this.setAttributeNode(one); },
    removeAttributeNode(one) { if (!this.hasAttribute(one.name)) throw new DOMException("Failed to execute 'removeAttributeNode' on 'Element': The node provided is owned by another element.", 'NotFoundError'); this.removeAttribute(one.name); return one; },
    scrollIntoViewIfNeeded() { this.scrollIntoView({ block: 'nearest' }); },
    requestPointerLock() { return Promise.reject(new DOMException('Pointer lock is not available.', 'NotSupportedError')); },
});
own(window.HTMLSelectElement.prototype, {
    item(at) { return this.options[at] ?? null; },
    namedItem(name) { return [...this.options].find(one => one.id === name || one.getAttribute('name') === name) ?? null; },
    // С номером — убрать пункт списка, без него — сам список со страницы.
    remove(...at) { if (at.length) this.options[at[0]]?.remove(); else window.Element.prototype.remove.call(this); },
});
const inputs = {
    get popoverTargetElement() { return this.getRootNode().getElementById?.(this.getAttribute('popovertarget') ?? '') ?? null; }, set popoverTargetElement(node) { if (node) this.setAttribute('popovertarget', node.id); else this.removeAttribute('popovertarget'); },
    get popoverTargetAction() { return this.getAttribute('popovertargetaction') ?? 'toggle'; }, set popoverTargetAction(value) { this.setAttribute('popovertargetaction', value); },
};
extend('HTMLInputElement', inputs);
extend('HTMLButtonElement', { get commandForElement() { return this.getRootNode().getElementById?.(this.getAttribute('commandfor') ?? '') ?? null; } });
extend('HTMLButtonElement', inputs);
const typed = {
    setRangeText(text, from = this.selectionStart, to = this.selectionEnd, how = 'preserve') {
        let { selectionStart: start, selectionEnd: end, value } = this;
        const size = `${text}`.length, grow = size - (to - from);
        this.value = value.slice(0, from) + text + value.slice(to);
        if (how === 'select') [start, end] = [from, from + size];
        else if (how === 'start') start = end = from;
        else if (how === 'end') start = end = from + size;
        else { start = start > to ? start + grow : start > from ? from : start; end = end > to ? end + grow : end > from ? from + size : end; }
        this.setSelectionRange(start, end);
    },
};
extend('HTMLInputElement', typed);
extend('HTMLTextAreaElement', typed);
extend('HTMLFormElement', { get relList() { return $.tokens(this, 'rel'); } });
extend('HTMLIFrameElement', { get sandbox() { return $.tokens(this, 'sandbox'); }, getSVGDocument() { return null; } });
extend('HTMLImageElement', { get x() { return Math.round(this.getBoundingClientRect().x + $.view(2)); }, get y() { return Math.round(this.getBoundingClientRect().y + $.view(3)); } });
extend('HTMLScriptElement', { get blocking() { return $.tokens(this, 'blocking'); } });
window.HTMLScriptElement.supports = type => ['classic', 'module', 'importmap'].includes(`${type}`);
extend('HTMLTableElement', {
    createCaption() { return this.caption ?? this.insertBefore(document.createElement('caption'), this.firstChild); }, deleteCaption() { this.caption?.remove(); },
    createTFoot() { return this.tFoot ?? this.appendChild(document.createElement('tfoot')); }, deleteTFoot() { this.tFoot?.remove(); }, deleteTHead() { this.tHead?.remove(); },
});
extend('ShadowRoot', {
    get styleSheets() { return sheetsOf(this); }, get fullscreenElement() { return null; }, get pointerLockElement() { return null; }, get pictureInPictureElement() { return null; },
    elementFromPoint(x, y) { return this.elementsFromPoint(x, y)[0] ?? null; },
    elementsFromPoint(x, y) { return [...this.querySelectorAll('*')].reverse().filter(node => { const rect = $.rect(node); return rect && x >= rect[0] && y >= rect[1] && x < rect[0] + rect[2] && y < rect[1] + rect[3]; }); },
    getAnimations() { return [...this.querySelectorAll('*')].flatMap(node => node.getAnimations()); },
    getSelection() { return selection; }, getHTML() { return this.innerHTML; }, setHTMLUnsafe(text) { this.innerHTML = text; },
});
constants(window.KeyboardEvent, 'DOM_KEY_LOCATION_STANDARD DOM_KEY_LOCATION_LEFT DOM_KEY_LOCATION_RIGHT DOM_KEY_LOCATION_NUMPAD');
extend('UIEvent', { initUIEvent(type, bubbles, cancelable, view, detail) { this.initEvent(type, bubbles, cancelable); Object.assign(this, { view, detail }); } });
extend('KeyboardEvent', { initKeyboardEvent(type, bubbles, cancelable, view, key, location) { this.initEvent(type, bubbles, cancelable); Object.assign(this, { view, key, location }); } });
const TimeRanges = kind('TimeRanges', { get length() { return 0; }, start() { throw new DOMException('The index provided is greater than or equal to the maximum bound (0).', 'IndexSizeError'); }, end() { return this.start(); } });
constants(window.HTMLMediaElement, 'NETWORK_EMPTY NETWORK_IDLE NETWORK_LOADING NETWORK_NO_SOURCE');
constants(window.HTMLMediaElement, 'HAVE_NOTHING HAVE_METADATA HAVE_CURRENT_DATA HAVE_FUTURE_DATA HAVE_ENOUGH_DATA');
extend('HTMLMediaElement', { get buffered() { return like(TimeRanges, {}); }, get played() { return like(TimeRanges, {}); }, get seekable() { return like(TimeRanges, {}); }, get defaultPlaybackRate() { return 1; }, set defaultPlaybackRate(value) {}, get textTracks() { return []; }, get srcObject() { return null; }, set srcObject(value) {}, get preservesPitch() { return true; }, set preservesPitch(value) {} });
extend('HTMLVideoElement', { get videoWidth() { return 0; }, get videoHeight() { return 0; } });
// Старые функции строк: `'текст'.link(адрес)`.
for (const [name, tag, attr] of [['anchor', 'a', 'name'], ['big', 'big'], ['blink', 'blink'], ['bold', 'b'], ['fixed', 'tt'], ['fontcolor', 'font', 'color'], ['fontsize', 'font', 'size'], ['italics', 'i'], ['link', 'a', 'href'], ['small', 'small'], ['strike', 'strike'], ['sub', 'sub'], ['sup', 'sup']])
    hide(String.prototype, name, { [name](value) { return `<${tag}${attr ? ` ${attr}="${`${value}`.replaceAll('"', '&quot;')}"` : ''}>${this}</${tag}>`; } }[name]);
for (const Kind of [Map, WeakMap]) {
    hide(Kind.prototype, 'getOrInsert', function getOrInsert(key, value) { if (this.has(key)) return this.get(key); this.set(key, value); return value; });
    hide(Kind.prototype, 'getOrInsertComputed', function getOrInsertComputed(key, make) { if (this.has(key)) return this.get(key); const value = make(key); this.set(key, value); return value; });
}
// Только узнаваемые имена: своих объектов такого вида браузер не создаёт или отдаёт их простыми списками.
for (const name of ['RadioNodeList', 'HTMLOptionsCollection', 'HTMLFormControlsCollection', 'HTMLAllCollection', 'FileList', 'DOMStringMap', 'DOMStringList', 'DOMRectList', 'DataTransfer', 'DataTransferItem', 'DataTransferItemList', 'Touch', 'TouchList', 'StaticRange', 'CDATASection', 'ProcessingInstruction', 'ElementInternals', 'UserActivation', 'MimeTypeArray', 'PluginArray', 'PerformanceObserverEntryList', 'ReadableStreamBYOBReader']) if (!(name in window)) kind(name);
// Где находится человек, браузер не знает и сайтам отвечает так, будто ему запретили говорить.
const refuse = (done, failed) => { if (typeof failed === 'function') setTimeout(() => failed(like(GeolocationPositionError, { code: 1, message: 'User denied Geolocation' }))); };
const GeolocationPositionError = constants(kind('GeolocationPositionError', 'code message'), 'PERMISSION_DENIED POSITION_UNAVAILABLE TIMEOUT', 1), Geolocation = kind('Geolocation', { getCurrentPosition: refuse, watchPosition(done, failed) { refuse(done, failed); return 1; }, clearWatch() {} });
const Permissions = kind('Permissions', { async query({ name }) { const status = like(PermissionStatus, { name, state: 'denied' }); return status; } }), PermissionStatus = kind('PermissionStatus', { get name() { return this[S].name; }, get state() { return this[S].state; }, get onchange() { return null; }, set onchange(value) {} }, EventTarget);
const VisualViewport = kind('VisualViewport', undefined, EventTarget), ScreenOrientation = kind('ScreenOrientation', { get type() { return 'landscape-primary'; }, get angle() { return 0; }, async lock() { throw new DOMException('screen.orientation.lock() is not available on this device.', 'NotSupportedError'); }, unlock() {} }, EventTarget);
listen(ScreenOrientation.prototype, ['change']);

// ───────── Документ и окно ─────────

const ready = Promise.resolve();
class FontFace { constructor(family, source, about = {}) { Object.assign(this, { family, status: 'loaded', loaded: Promise.resolve(this), style: 'normal', weight: 'normal' }, about); } load() { return Promise.resolve(this); } }
const fonts = Object.assign(new EventTarget(), { status: 'loaded', size: 0, load() { return Promise.resolve([]); }, check() { return true; }, add() { return this; }, delete() { return false; }, clear() {}, forEach() {}, has() { return false; }, values() { return [][Symbol.iterator](); } });
fonts.ready = Promise.resolve(fonts);
listen(fonts, ['loading', 'loadingdone', 'loadingerror']);
hide(window, 'FontFace', FontFace);
const sheetsOf = root => Object.assign([...root.querySelectorAll('style,link')].map(node => node.sheet).filter(Boolean), { item(at) { return this[at] ?? null; } });
extend('Document', {
    get location() { return this === document ? location : null; },
    set location(url) { location.assign(url); },
    get implementation() { return implementation; },
    get hidden() { return false; },
    get visibilityState() { return 'visible'; },
    get fonts() { return fonts; },
    get styleSheets() { return sheetsOf(this); },
    get fullscreenElement() { return null; }, get fullscreenEnabled() { return false; }, get pointerLockElement() { return null; }, get pictureInPictureElement() { return null; },
    get embeds() { return this.getElementsByTagName('embed'); },
    get lastModified() { return new Date().toLocaleString('en-US'); },
    get dir() { return this.documentElement?.dir ?? ''; }, set dir(value) { this.documentElement.dir = value; },
    get timeline() { return { currentTime: $.now() }; },
    hasFocus() { return true; },
    execCommand() { return false; }, queryCommandSupported() { return false; }, queryCommandEnabled() { return false; }, queryCommandState() { return false; }, queryCommandIndeterm() { return false; }, queryCommandValue() { return ''; },
    get designMode() { return 'off'; }, set designMode(value) {}, get anchors() { return this.querySelectorAll('a[name]'); }, get applets() { return this.querySelectorAll('applet'); }, get plugins() { return this.embeds; },
    createAttributeNS(space, name) { return this.createAttribute(name); }, createCDATASection(text) { return this.createTextNode(text); }, createProcessingInstruction(name, text) { return this.createComment(`?${name} ${text}?`); },
    caretRangeFromPoint(x, y) { const node = this.elementFromPoint(x, y); if (!node) return null; const range = new Range(); range.setStart(node, 0); range.collapse(true); return range; }, exitPointerLock() {}, async hasStorageAccess() { return true; }, async requestStorageAccess() {},
    createEvent(name) {
        const Kind = { event: Event, events: Event, htmlevents: Event, uievent: window.UIEvent, uievents: window.UIEvent, mouseevent: MouseEvent, mouseevents: MouseEvent, keyboardevent: KeyboardEvent, customevent: window.CustomEvent, focusevent: FocusEvent, messageevent: MessageEvent }[`${name}`.toLowerCase()];
        if (!Kind) throw new DOMException(`The provided event type ('${name}') is invalid.`, 'NotSupportedError');
        return new Kind('');
    },
    createRange() { return new Range(); },
    createTreeWalker(root, what, filter) { return new TreeWalker(root, what ?? undefined, filter); },
    createNodeIterator(root, what, filter) { return new NodeIterator(root, what ?? undefined, filter); },
    createAttribute(name) { const node = document.createElement('i'); node.setAttribute(name, ''); return node.getAttributeNode(name); },
    getSelection() { return selection; },
    getAnimations() { return [...animations.values()].flat(); },
    open() { return this; }, close() {},
    exitFullscreen() { return Promise.resolve(); },
});
const queries = new Set();
class MediaQueryList extends EventTarget {
    constructor(media) { super(); hide(this, S, { media, now: $.media(media) }); }
    get media() { return this[S].media; }
    get matches() { return $.media(this[S].media); }
    addListener(run) { this.addEventListener('change', run); }
    removeListener(run) { this.removeEventListener('change', run); }
    addEventListener(type, run, options) { queries.add(this); super.addEventListener(type, run, options); }
}
listen(MediaQueryList.prototype, ['change']);
class Navigator {
    get userAgent() { return $.agent(); }
    get appVersion() { return $.agent().replace(/^Mozilla\//, ''); }
    get appName() { return 'Netscape'; }
    get appCodeName() { return 'Mozilla'; }
    get product() { return 'Gecko'; }
    get productSub() { return '20030107'; }
    get platform() { return 'OS31'; }
    get vendor() { return ''; }
    get language() { return $.language(); }
    get languages() { const one = $.language(), short = one.split('-')[0]; return Object.freeze(short === 'en' ? [one, short] : [one, short, 'en']); }
    get onLine() { return true; }
    get cookieEnabled() { return true; }
    get doNotTrack() { return '1'; }
    get globalPrivacyControl() { return true; }
    get hardwareConcurrency() { return 1; }
    get maxTouchPoints() { return 0; }
    get webdriver() { return false; }
    get pdfViewerEnabled() { return false; }
    get plugins() { return []; }
    get mimeTypes() { return []; }
    get userActivation() { return { hasBeenActive: true, isActive: true }; }
    get clipboard() { return { writeText: async text => { $.copy(`${text}`); }, readText: async () => $.paste() }; }
    get vendorSub() { return ''; }
    get geolocation() { return single(Geolocation); }
    get permissions() { return single(Permissions); }
    getGamepads() { return []; }
    javaEnabled() { return false; }
    vibrate() { return false; }
    sendBeacon(url, body) { const [bytes, type] = bodyOf(body); const full = $.url(`${url}`, document.baseURI); if (full) $.request('POST', full[0], type ? ['Content-Type', type] : [], bytes, true, () => {}); return !!full; }
}
class Screen {
    get width() { return $.view(0); } get height() { return $.view(1); }
    get availWidth() { return $.view(0); } get availHeight() { return $.view(1); }
    get availLeft() { return 0; } get availTop() { return 0; }
    get colorDepth() { return 24; } get pixelDepth() { return 24; }
    get orientation() { return single(ScreenOrientation); }
}
// ── Время: что и когда случилось на странице.
const PerformanceEntry = kind('PerformanceEntry', { get name() { return this[S].name; }, get entryType() { return this[S].entryType; }, get startTime() { return this[S].startTime; }, get duration() { return this[S].duration; }, toJSON() { return { ...this[S] }; } });
class PerformanceMark extends EventTarget {
    constructor(name, options) { return like(PerformanceMark, { name: `${name}`, entryType: 'mark', startTime: options?.startTime ?? $.now(), duration: 0, detail: options?.detail ?? null }); }
    get detail() { return this[S].detail; }
}
Object.setPrototypeOf(PerformanceMark.prototype, PerformanceEntry.prototype);
const PerformanceMeasure = kind('PerformanceMeasure', 'detail', PerformanceEntry);
const PerformanceResourceTiming = kind('PerformanceResourceTiming', 'initiatorType nextHopProtocol workerStart redirectStart redirectEnd fetchStart domainLookupStart domainLookupEnd connectStart connectEnd secureConnectionStart requestStart responseStart responseEnd transferSize encodedBodySize decodedBodySize responseStatus', PerformanceEntry);
const PerformanceNavigationTiming = kind('PerformanceNavigationTiming', 'unloadEventStart unloadEventEnd domInteractive domContentLoadedEventStart domContentLoadedEventEnd domComplete loadEventStart loadEventEnd type redirectCount activationStart', PerformanceResourceTiming);
const PerformancePaintTiming = kind('PerformancePaintTiming', undefined, PerformanceEntry);
const PerformanceTiming = kind('PerformanceTiming', 'navigationStart unloadEventStart unloadEventEnd redirectStart redirectEnd fetchStart domainLookupStart domainLookupEnd connectStart connectEnd secureConnectionStart requestStart responseStart responseEnd domLoading domInteractive domContentLoadedEventStart domContentLoadedEventEnd domComplete loadEventStart loadEventEnd');
const PerformanceNavigation = kind('PerformanceNavigation', 'type redirectCount');
constants(PerformanceNavigation, 'TYPE_NAVIGATE TYPE_RELOAD TYPE_BACK_FORWARD');
const marks = [];
// Когда документ дошёл до каждой из своих ступеней, мс от начала загрузки; 0 — ещё не дошёл.
const steps = { domInteractive: 0, domContentLoadedEventStart: 0, domContentLoadedEventEnd: 0, domComplete: 0, loadEventStart: 0, loadEventEnd: 0 };
const zeros = names => Object.fromEntries(names.split(' ').map(name => [name, 0]));
const navigated = () => like(PerformanceNavigationTiming, {
    name: location.href, entryType: 'navigation', startTime: 0, duration: steps.loadEventEnd, initiatorType: 'navigation', nextHopProtocol: '', type: 'navigate', responseStatus: 200,
    ...zeros('workerStart redirectStart redirectEnd fetchStart domainLookupStart domainLookupEnd connectStart connectEnd secureConnectionStart requestStart responseStart responseEnd transferSize encodedBodySize decodedBodySize unloadEventStart unloadEventEnd redirectCount activationStart'), ...steps });
function unmark(type, name) { for (let at = marks.length; at--;) if (marks[at].entryType === type && (name === undefined || marks[at].name === name)) marks.splice(at, 1); }
class Performance extends EventTarget {
    now() { return $.now(); }
    get timeOrigin() { return $.origin(); }
    mark(name, options) { const mark = new PerformanceMark(name, options); if (marks.length > 200) marks.shift(); marks.push(mark); return mark; }
    measure(name, from, to) {
        const { start = from, end = to, duration, detail = null } = from && typeof from === 'object' ? from : {};
        const time = one => {
            if (one === undefined || typeof one === 'number') return one;
            const mark = marks.findLast(mark => mark.name === `${one}`);
            if (!mark && !(one in steps) && one !== 'navigationStart') throw new DOMException(`Failed to execute 'measure' on 'Performance': The mark '${one}' does not exist.`, 'SyntaxError');
            return mark ? mark.startTime : steps[one] ?? 0;
        };
        const last = time(end) ?? (duration !== undefined && start !== undefined ? time(start) + duration : $.now()), first = time(start === from && typeof from === 'object' ? undefined : start) ?? (duration !== undefined ? last - duration : 0);
        const one = like(PerformanceMeasure, { name: `${name}`, entryType: 'measure', startTime: first, duration: last - first, detail });
        marks.push(one);
        return one;
    }
    clearMarks(name) { unmark('mark', name); }
    clearMeasures(name) { unmark('measure', name); }
    clearResourceTimings() {}
    setResourceTimingBufferSize() {}
    getEntries() { return [navigated(), ...marks]; }
    getEntriesByType(type) { return this.getEntries().filter(one => one.entryType === type); }
    getEntriesByName(name, type) { return this.getEntries().filter(one => one.name === name && (type === undefined || one.entryType === type)); }
    get timing() {
        const start = Math.round($.origin()), times = zeros('unloadEventStart unloadEventEnd redirectStart redirectEnd secureConnectionStart');
        for (const name of 'navigationStart fetchStart domainLookupStart domainLookupEnd connectStart connectEnd requestStart responseStart responseEnd domLoading'.split(' ')) times[name] = start;
        for (const name in steps) times[name] = steps[name] ? Math.round(start + steps[name]) : 0;
        return like(PerformanceTiming, times);
    }
    get navigation() { return like(PerformanceNavigation, { type: 0, redirectCount: 0 }); }
    toJSON() { return { timeOrigin: this.timeOrigin, timing: { ...this.timing[S] }, navigation: { type: 0, redirectCount: 0 } }; }
}
class Crypto {
    getRandomValues(array) { $.random(array); return array; }
    randomUUID() { const bytes = $.random(new Uint8Array(16)); bytes[6] = bytes[6] & 15 | 64; bytes[8] = bytes[8] & 63 | 128; return [...bytes].map((byte, at) => ([4, 6, 8, 10].includes(at) ? '-' : '') + byte.toString(16).padStart(2, '0')).join(''); }
}
show(MediaQueryList, Navigator, Screen, Performance, PerformanceMark, Crypto);
const single = Kind => Object.create(Kind.prototype);
const navigator = single(Navigator), screen = single(Screen), performance = single(Performance), crypto = single(Crypto), customElements = single(CustomElementRegistry);
const viewport = Object.assign(single(VisualViewport), { scale: 1, offsetLeft: 0, offsetTop: 0 });
own(viewport, { get width() { return $.view(0); }, get height() { return $.view(1); }, get pageLeft() { return $.view(2); }, get pageTop() { return $.view(3); } });
listen(viewport, ['resize', 'scroll', 'scrollend']);
const say = level => (...values) => $.log(level, $.format(values));
const times = new Map();
const console = {
    log: say('log'), info: say('info'), warn: say('warn'), error: say('error'), debug: say('debug'), trace: say('debug'), dir: say('log'), table: say('log'), group: say('log'), groupCollapsed: say('log'), dirxml: say('log'),
    groupEnd() {}, clear() {}, count() {}, countReset() {}, profile() {}, profileEnd() {}, timeStamp() {},
    assert(good, ...values) { if (!good) $.log('error', `Assertion failed: ${$.format(values)}`); },
    time(name = 'default') { times.set(name, $.now()); },
    timeLog(name = 'default') { $.log('log', `${name}: ${$.now() - times.get(name)} ms`); },
    timeEnd(name = 'default') { this.timeLog(name); times.delete(name); },
};
const scrollTo = (...to) => $.scroll(false, ...to);
own(window, {
    window, self: window, frames: window, document, history, navigator, screen, performance, crypto, console, customElements,
    localStorage: $.localStorage, sessionStorage: $.sessionStorage, visualViewport: viewport,
    name: '', status: '', closed: false, opener: null, frameElement: null, length: 0, event: undefined, isSecureContext: true, crossOriginIsolated: false,
    devicePixelRatio: 1, screenX: 0, screenY: 0, screenLeft: 0, screenTop: 0, originAgentCluster: false,
    Image, Option, Audio, structuredClone, clientInformation: navigator, WebKitMutationObserver: MutationObserver,
    ...Object.fromEntries(['locationbar', 'menubar', 'personalbar', 'scrollbars', 'statusbar', 'toolbar'].map(name => [name, { visible: true }])),
    get location() { return location; }, set location(url) { location.assign(url); },
    get top() { return window; }, get parent() { return window; },
    get origin() { return location.origin; },
    get innerWidth() { return $.view(0); }, get innerHeight() { return $.view(1); }, get outerWidth() { return $.view(0); }, get outerHeight() { return $.view(1); },
    get scrollX() { return $.view(2); }, get scrollY() { return $.view(3); }, get pageXOffset() { return $.view(2); }, get pageYOffset() { return $.view(3); },
    scroll: scrollTo, scrollTo, scrollBy: (...by) => $.scroll(true, ...by),
    matchMedia(text) { return new MediaQueryList(`${text}`); },
    getSelection() { return selection; },
    getComputedStyle: $.computed,
    setTimeout, clearTimeout, setInterval: $.setInterval, clearInterval: $.clearTimeout, requestAnimationFrame: $.nextFrame, cancelAnimationFrame: $.dropFrame, queueMicrotask: $.queueMicrotask,
    setImmediate: undefined,
    requestIdleCallback(run, options) { return setTimeout(() => { const until = $.now() + 12; run({ didTimeout: false, timeRemaining: () => Math.max(0, until - $.now()) }); }, 1); },
    cancelIdleCallback(id) { clearTimeout(id); },
    postMessage(data, target) { const message = structuredClone(data); $.task(() => fire(window, 'message', { data: message, origin: location.origin, source: window }, MessageEvent)); },
    alert(text = '') { $.log('info', `${text}`); $.notice(`${text}`); }, confirm(text = '') { $.notice(`${text}`); return true; }, prompt(text, usual = null) { return usual; },
    open(url = '', target = '') { if (url) { const full = $.url(`${url}`, document.baseURI); if (full) $.go(full[0], false, target, false); } return null; },
    close() {}, stop() {}, print() {}, focus() {}, blur() {}, moveTo() {}, moveBy() {}, resizeTo() {}, resizeBy() {},
    reportError(error) { report(error); },
    atob: $.atob, btoa: $.btoa,
    get external() { return {}; },
});
delete window.setImmediate;
['window', 'document', 'location', 'top'].forEach(name => Object.defineProperty(window, name, { configurable: false }));

// ───────── Мышь и клавиатура ─────────

const mods = bits => ({ ctrlKey: !!(bits & 1), shiftKey: !!(bits & 2), altKey: !!(bits & 4), metaKey: !!(bits & 8) });
let under = null, pressed = null, lastClick = { time: -1000, node: null, count: 0 };
const points = (type, x, y, button, buttons, bits, more) => ({ bubbles: true, cancelable: true, composed: true, view: window, clientX: x, clientY: y, screenX: x, screenY: y, button, buttons, ...mods(bits), pointerId: 1, pointerType: 'mouse', isPrimary: true, pressure: buttons ? 0.5 : 0, ...more });
function both(node, type, x, y, button, buttons, bits, more) {
    let good = true;
    if ($.wants('pointer' + type)) good = dispatch(node, make(PointerEvent, 'pointer' + type, points(type, x, y, button, buttons, bits, more)));
    if ($.wants('mouse' + type)) good = dispatch(node, make(MouseEvent, 'mouse' + type, points(type, x, y, button, buttons, bits, more))) && good;
    return good;
}
function chain(node) { const list = []; for (; node && node.nodeType === 1; node = node.parentElement ?? node.getRootNode().host) list.push(node); return list; }
// what: 0 — сдвинулась, 1 — кнопку нажали, 2 — отпустили, 3 — ушла за пределы страницы.
function mouse(node, what, x, y, button, buttons, bits) {
    if (what !== 3) node ??= document.documentElement;
    if (!node && !under) return true;
    if (node !== under) {
        const old = under, was = chain(old), now = chain(node);
        under = node;
        if (old && old.isConnected) {
            both(old, 'out', x, y, button, buttons, bits, { relatedTarget: node });
            for (const one of was) if (!now.includes(one)) both(one, 'leave', x, y, button, buttons, bits, { relatedTarget: node, bubbles: false, cancelable: false });
        }
        if (!node) return true;
        both(node, 'over', x, y, button, buttons, bits, { relatedTarget: old });
        for (const one of now.reverse()) if (!was.includes(one)) both(one, 'enter', x, y, button, buttons, bits, { relatedTarget: old, bubbles: false, cancelable: false });
    }
    if (what === 0) return both(node, 'move', x, y, 0, buttons, bits);
    if (what === 1) {
        pressed = node;
        if (popovers.length) closePopovers(node.closest?.('[popovertarget]') ? popovers.find(one => one.id === node.closest('[popovertarget]').getAttribute('popovertarget')) ?? node : node);
        const good = both(node, 'down', x, y, button, buttons, bits, { detail: 1 });
        // Нажали — курсор ввода уходит туда, где нажали, или никуда.
        if (good) {
            let target = node;
            while (target && !$.canFocus(target)) target = target.parentElement ?? target.getRootNode?.().host ?? null;
            focusOn(target, { preventScroll: true });
            if (target) $.placeCaret(target, x, y);
        }
        return good;
    }
    both(node, 'up', x, y, button, buttons, bits, { detail: 1 });
    if (!pressed) return true;
    // Нажали на одном, отпустили на другом — нажатие достаётся общему родителю.
    let target = pressed;
    pressed = null;
    while (target && !target.contains(node)) target = target.parentElement;
    if (!target || target.closest('button,input,select,textarea,option')?.disabled) return true;
    if (button === 2) return dispatch(target, make(PointerEvent, 'contextmenu', points('', x, y, button, buttons, bits)));
    if (button) return dispatch(target, make(PointerEvent, 'auxclick', points('', x, y, button, buttons, bits)));
    const time = $.now();
    lastClick = { time, node: target, count: time - lastClick.time < 500 && lastClick.node === target ? lastClick.count + 1 : 1 };
    const good = dispatch(target, make(PointerEvent, 'click', points('', x, y, button, buttons, bits, { detail: lastClick.count })));
    if (lastClick.count === 2) dispatch(target, make(MouseEvent, 'dblclick', points('', x, y, button, buttons, bits, { detail: 2 })));
    if (good && target.closest('select')) { const list = target.closest('select'); if (!list.multiple && !list.disabled) $.openList(list); }
    return good;
}
const wheel = (node, x, y, dx, dy, bits) => !$.wants('wheel') || dispatch(node ?? document.documentElement, make(window.WheelEvent, 'wheel', points('', x, y, 0, 0, bits, { deltaX: dx, deltaY: dy })));
// Пользователь выбрал пункт в раскрывшемся списке.
function choose(list, index) {
    if (list.selectedIndex === index) return;
    list.selectedIndex = index;
    fire(list, 'input', { bubbles: true, composed: true });
    fire(list, 'change', { bubbles: true });
}
const typing = node => node.localName === 'textarea' || node.localName === 'input' && !['checkbox', 'radio', 'button', 'submit', 'reset', 'image', 'range', 'color', 'file'].includes(node.type);
function edit(node, from, to, text, kind) {
    if (node.readOnly || node.disabled) return;
    const init = { bubbles: true, composed: true, data: text || null, inputType: kind };
    if ($.wants('beforeinput') && !dispatch(node, make(InputEvent, 'beforeinput', { ...init, cancelable: true }))) return;
    const { value, maxLength } = node;
    if (maxLength >= 0 && text) text = text.slice(0, Math.max(0, maxLength - value.length + to - from));
    (node[S] || hide(node, S, {})).typed = true;
    node.value = value.slice(0, from) + text + value.slice(to);
    node.setSelectionRange(from + text.length, from + text.length);
    fire(node, 'input', init, InputEvent);
}
// down — нажали или отпустили; key — имя клавиши или знак, code — её место на клавиатуре.
function key(down, name, code, number, bits, repeat) {
    const node = $.focused() ?? document.body ?? document.documentElement;
    if (!node) return false;
    const init = { bubbles: true, cancelable: true, composed: true, view: window, key: name, code, keyCode: number, which: number, repeat, ...mods(bits) };
    if (!down) {
        const good = dispatch(node, make(KeyboardEvent, 'keyup', init));
        if (good && name === ' ' && (buttonType(node) || node.localName === 'summary') && !typing(node)) node.click();
        return true;
    }
    if (!dispatch(node, make(KeyboardEvent, 'keydown', init))) return true;
    if (name === 'Escape') {
        const last = popovers.findLast(one => one.popover === 'auto'), modal = [...document.querySelectorAll('dialog:modal')].pop();
        if (last) { last.hidePopover(); return true; }
        if (modal) { modal.requestClose(); return true; }
    }
    const letter = [...name].length === 1 && !(bits & 9);
    if ((letter || name === 'Enter') && $.wants('keypress')) {
        const sign = name === 'Enter' ? 13 : name.codePointAt(0);
        if (!dispatch(node, make(KeyboardEvent, 'keypress', { ...init, keyCode: sign, charCode: sign, which: sign }))) return true;
    }
    if (name === 'Tab' && !(bits & 5)) { const next = $.nextFocus(!!(bits & 2)); if (next) focusOn(next, { focusVisible: true }); return true; }
    if (node.localName === 'select') {
        const step = { ArrowDown: 1, ArrowUp: -1 }[name];
        if (step) { choose(node, Math.max(0, Math.min(node.length - 1, node.selectedIndex + step))); return true; }
        if (name === ' ' || name === 'Enter') { $.openList(node); return true; }
        return false;
    }
    if (typing(node)) {
        const { value, selectionStart: from, selectionEnd: to } = node, many = node.localName === 'textarea';
        const word = (at, step) => { do at += step; while (at > 0 && at < value.length && !(/\s/.test(value[at - 1]) && /\S/.test(value[at]))); return Math.max(0, Math.min(value.length, at)); };
        const line = at => value.lastIndexOf('\n', at - 1) + 1, end = at => { const next = value.indexOf('\n', at); return next < 0 ? value.length : next; };
        const move = at => { if (bits & 2) $.stretch(node, at); else node.setSelectionRange(at, at); return true; };
        const head = $.caretOf(node);
        if (letter) { edit(node, from, to, name, 'insertText'); return true; }
        switch (name) {
            case 'Backspace': if (from !== to || from) edit(node, from === to ? (bits & 1 ? word(from, -1) : from - (value.codePointAt(from - 2) > 0xFFFF ? 2 : 1)) : from, to, '', 'deleteContentBackward'); return true;
            case 'Delete': if (from !== to || to < value.length) edit(node, from, from === to ? (bits & 1 ? word(to, 1) : to + (value.codePointAt(to) > 0xFFFF ? 2 : 1)) : to, '', 'deleteContentForward'); return true;
            case 'ArrowLeft': return move(bits & 1 ? word(head, -1) : from !== to && !(bits & 2) ? from : Math.max(0, head - 1));
            case 'ArrowRight': return move(bits & 1 ? word(head, 1) : from !== to && !(bits & 2) ? to : Math.min(value.length, head + 1));
            case 'Home': return move(bits & 1 ? 0 : line(head));
            case 'End': return move(bits & 1 ? value.length : end(head));
            case 'ArrowUp': if (many) { const start = line(head); return start ? move(Math.min(line(start - 1) + head - start, start - 1)) : move(0); } return false;
            case 'ArrowDown': if (many) { const next = end(head) + 1; return next > value.length ? move(value.length) : move(Math.min(next + head - line(head), end(next))); } return false;
            case 'Enter': if (many) { edit(node, from, to, '\n', 'insertLineBreak'); return true; } break;
        }
        if (bits & 1) switch (code) {
            case 'KeyA': node.select(); return true;
            case 'KeyC': if (from !== to) $.copy(value.slice(from, to)); return true;
            case 'KeyX': if (from !== to) { $.copy(value.slice(from, to)); edit(node, from, to, '', 'deleteByCut'); } return true;
            case 'KeyV': { const text = $.paste(); if (text) edit(node, from, to, many ? text : text.replace(/[\r\n]+/g, ' '), 'insertFromPaste'); return true; }
        }
    }
    if (name === 'Enter') {
        if (node.localName === 'a' || node.localName === 'button' || node.localName === 'summary' || ['submit', 'image', 'reset', 'button'].includes(buttonType(node))) { node.click(); return true; }
        if (node.localName === 'input' && node.form) {
            // Ввод в поле отправляет форму так, будто нажали её первую кнопку.
            if ('value' in node && node.value !== atFocus) { atFocus = node.value; fire(node, 'change', { bubbles: true }); }
            const button = [...node.form.elements].find(field => ['submit', 'image'].includes(buttonType(field)));
            if (button) button.click(); else submit(node.form, null);
            return true;
        }
    }
    if (name === ' ' && (node.localName === 'button' || node.localName === 'summary' || buttonType(node))) return true;
    return false;
}

// Что из этого зовёт сам браузер.
return {
    error: (message, name) => new DOMException(message, name),
    rect: rectOf, records: deliver, attribute, arrive, leave, moved, mouse, wheel, key, choose, report,
    fire(node, type, bubbles, cancelable) {
        const note = name => { steps[name] ||= performance.now(); };
        const step = type === 'DOMContentLoaded' ? 'domContentLoadedEvent' : type === 'load' && !node ? 'loadEvent' : '';
        if (type === 'readystatechange') note(document.readyState === 'complete' ? 'domComplete' : 'domInteractive');
        if (step) note(`${step}Start`);
        fire(node ?? window, type, { bubbles, cancelable });
        if (step) note(`${step}End`);
        // Страница разобрана: курсор встаёт в поле, которое она для этого назвала, — если его ещё не поставил кто-то другой.
        if (type === 'DOMContentLoaded' && !$.focused()) [...document.querySelectorAll('[autofocus]')].find(one => $.canFocus(one))?.focus();
    },
    rejection(promise, reason) { if (dispatch(window, make(window.PromiseRejectionEvent, 'unhandledrejection', { cancelable: true, promise, reason }))) $.log('error', `Uncaught (in promise) ${$.report(reason)[4]}`); },
    // Раз в кадр, когда раскладка или прокрутка могли поменяться.
    look() { let again = false; for (const one of [...sizes]) again = measure(one) || again; for (const one of [...sights]) look(one); return again; },
    resize() {
        fire(window, 'resize');
        fire(viewport, 'resize');
        for (const query of queries) { const now = query.matches; if (now !== query[S].now) { query[S].now = now; fire(query, 'change', { matches: now, media: query.media }, window.MediaQueryListEvent); } }
    },
    focus: focusOn,
    // Есть ли на странице набранное человеком, что жалко потерять: письмо, комментарий, наполовину заполненная анкета. Одно поле с парой
    // слов — скорее всего, поиск: его набрать заново недолго.
    filling() {
        let count = 0;
        for (const field of document.querySelectorAll('input,textarea')) {
            if (!field[S]?.typed || !field.value || !field.isConnected) continue;
            if (field.localName === 'textarea' || ++count > 1) return true;
        }
        return false;
    },
};
})
