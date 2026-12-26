//! Что бывает, когда на что-нибудь нажали.
use os::{alloc::string::String, evorun::Choice};

pub type Canvas<'a> = os::ui::Canvas<'a, Act>;
pub type Zone = os::ui::Zone<Act>;

/// Что сделать. Одно и то же действие бывает у виджета, у пункта меню и у строки «Пуска».
#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    /// «Пуск» целиком и его страницы: программы, вкладки «Настроек», открытые окна.
    Start,
    Applications,
    Settings,
    Opened,
    /// Окно «Настройки» на этой вкладке или строке: имена — в `common/options.rs`. Пусто — как было в прошлый раз.
    Option(&'static str),
    /// Программы, которые есть всегда.
    Files(String),
    Console,
    /// Wild Commander: сначала спросить, потом отдать ему Evo.
    Commander,
    GiveEvo,
    /// Приложение или файл с диска.
    Open(String),
    /// То же из «Пуска»: дискету — сразу, с тем, что выбрали в прошлый раз.
    Play(String),
    /// Окно программы: показать, а если оно уже впереди — спрятать; просто показать; спрятать; закрыть.
    Window(u32),
    Raise(u32),
    Hide(u32),
    Shut(u32),
    /// Значок на столе.
    Icon(usize),
    Refresh,
    Calendar,
    Month(i32),
    /// Окно сети: Wi-Fi и доступ к файлам этой ОС с других компьютеров. Выключатель, выбранная сеть, войти.
    Networks,
    Switch(bool),
    Network(usize),
    Join,
    /// Открыть или закрыть доступ: `widgets::SHARES`; какую строку анкеты заполняем.
    Share(usize, bool),
    Field(usize),
    /// Язык ввода: следующий по порядку или этот.
    NextLanguage,
    Speak(u32),
    /// Плита громкости; сама громкость; без звука.
    Sound,
    Volume(i32),
    Mute(bool),
    /// Записать настройку.
    Set(&'static str, String),
    /// Окно о программе: галочка «Добавить в программы», группа, новая группа, её имя набрано или передумали, главная кнопка.
    Tick,
    Pick(String),
    NewGroup,
    Named,
    Untype,
    Launch,
    /// Как запускать дискету: окно параметров, другой выбор, запомнить его, не запуская.
    Tune(String),
    Choose(Choice),
    Keep,
    /// Программа в «Пуске», по её пути: добавить, выбрать другую группу, убрать, забыть совсем, искать на дисках, взять найденную.
    Shelve(String),
    Regroup(String),
    Away(String),
    Forget(String),
    Hunt(String),
    Take(String),
    /// Записи программы остались на прежнем месте: перенести их или запустить без них. Откуда и куда.
    Carry(String, String),
    Leave(String),
    /// Группа: свернуть или развернуть, поставить на панель или убрать, показать её программы, переименовать, распустить.
    Fold(String),
    Pin(String),
    Group(String),
    Rename(String),
    Disband(String),
    /// Пункт, который дала программа.
    Item(u32),
    Close,
}
